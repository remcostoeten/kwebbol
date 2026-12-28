use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate, Timelike};
use gpui_kit::component::input::{
    Enter, Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveUp, Paste, Textarea, TextareaState,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use gpui_kit::component::Theme;
use gpui_kit::component::tooltip::Tooltip;

mod chat_menu;
mod save_contact;

use chat_menu::ChatMenu;

use crate::emoji::{self, Emoji};
use crate::files::{PendingFile, can_paste};
use crate::formatting::{self, Formatted, Mark};
use crate::images::{Fit, picture};
use crate::cards::contact_jid;
use crate::links::find_links;
use crate::model::{
    Attachment, Chat, ChatId, Delivery, Media, Member, Message, MessageId, PollInfo, Sender, SharedContact, Transfer,
    VoiceNote, WireId, duration, today,
};
use crate::palette::px;
use crate::palette::*;
use crate::mentions::{mention_query, mention_ranges, search_members};
use crate::programs::program;
use crate::smileys::{Draft, Replacement};
use crate::store::{AfterDownload, FileDetails, Store};
use gpui_empty_states::{EmptyState, EmptyStateAction, EmptyStateSize, Illustration};

use crate::ui::app::{NewChat, Search};
use crate::ui::attach::{AttachChoice, AttachEvent, AttachMenu};
use crate::ui::emoji::{EMOJI_FONT, EmojiPicker, PickerEvent};
use crate::ui::sticker_picker::{StickerEvent, StickerPicker};
use crate::ui::link_preview::{LinkPreviewBar, LinkPreviewRemoved};
use crate::ui::parts::{avatar, empty_colors, icon, icon_button, pressable, text_button, tick};
use crate::ui::player::VideoPlayer;
use crate::ui::recorder::{Recorder, RecorderEvent};
use crate::ui::sidebar::chat_picture;
use crate::voice::{bars, next_speed, playback_filter, speed_label};

const COLUMN: f32 = 900.;
const NAME_MATCHES: usize = 8;
const MENU_REOPEN_GUARD: Duration = Duration::from_millis(200);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(120);
const LOAD_OLDER_WITHIN: usize = 10;
const FLASH_FOR: Duration = Duration::from_millis(900);
const COPIED_FOR: Duration = Duration::from_millis(1500);
const BUBBLE_IN: u32 = 0x191919;
const BUBBLE_OUT: u32 = 0x282828;
const NEST_IN: u32 = 0x222222;
const NEST_OUT: u32 = 0x333333;
const BUBBLE_MAX: f32 = 520.;
const BUBBLE_RADIUS: f32 = 16.;
const BUBBLE_TIGHT: f32 = 5.;
const EDIT_WINDOW_MINUTES: i64 = 15;
const TYPING_REFRESH: Duration = Duration::from_secs(4);
const TYPING_IDLE: Duration = Duration::from_secs(5);
const ACTION_SIZE: f32 = 26.;
const ACTION_GAP: f32 = 2.;
const QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];
const PHOTO_MAX_W: f32 = 300.;
const PHOTO_MAX_H: f32 = 320.;
const BUBBLE_BARS: usize = 40;
const SKIP_SECONDS: f32 = 5.;
const BUBBLE_BAR_LOW: f32 = 4.;
const BUBBLE_BAR_GROWTH: f32 = 20.;
const LIGHTBOX_INK: u32 = 0xf2f2f2;
const LIGHTBOX_QUIET: u32 = 0xb4b4b4;

mod marked;

type OpenRecorder = (Entity<Recorder>, Subscription);

pub struct ForwardMessage(pub MessageId);

pub struct OpenMessageInfo(pub MessageId);

pub struct OpenCard(pub AttachChoice);

pub struct OpenInfo;

pub const REPORT_NOTE: &str = "WhatsApp gets this person's phone number, and which message they sent you last and when. It does not get the text. They are not told about the report.";

pub struct MessageContact {
    pub jid: String,
    pub name: String,
}

struct Completion {
    range: Range<usize>,
    choices: Choices,
    selected: usize,
}

enum Choices {
    Emoji(Vec<&'static Emoji>),
    Members(Vec<Member>),
}

impl Choices {
    fn len(&self) -> usize {
        match self {
            Choices::Emoji(emoji) => emoji.len(),
            Choices::Members(members) => members.len(),
        }
    }
}

struct Playing {
    id: MessageId,
    audio: Arc<[u8]>,
    child: Option<Child>,
    offset: f32,
    since: Option<Instant>,
}

impl Playing {
    fn running(&self) -> bool {
        self.since.is_some()
    }

    fn position(&self, speed: f32) -> f32 {
        self.offset + self.since.map_or(0., |since| since.elapsed().as_secs_f32() * speed)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Menu {
    More,
    Emoji,
    Attach,
    Stickers,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ThreadRow {
    Day(NaiveDate),
    Turn { start: usize, end: usize, first: MessageId },
    Typing,
}

impl ThreadRow {
    fn is_same_item(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Turn { first, .. }, Self::Turn { first: other, .. }) => first == other,
            _ => self == other,
        }
    }

    fn length(&self) -> usize {
        match self {
            Self::Turn { start, end, .. } => end - start,
            _ => 1,
        }
    }
}

struct ThreadPane {
    conversation: WeakEntity<Conversation>,
    _subscription: Subscription,
}

impl Render for ThreadPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let thread = self.conversation.update(cx, |conversation, cx| {
            list(
                conversation.list.clone(),
                cx.processor(|this, ix, window, cx| this.render_row(ix, window, cx)),
            )
            .size_full()
        });
        div().size_full().children(thread.ok())
    }
}

pub struct Conversation {
    store: Entity<Store>,
    composer: Entity<TextareaState>,
    draft: Draft,
    kept_drafts: HashMap<ChatId, Draft>,
    pending: HashMap<ChatId, Vec<PendingFile>>,
    completion: Option<Completion>,
    dismissed_name: Option<usize>,
    mentioned: Vec<Member>,
    find: Entity<InputState>,
    chat_id: Option<ChatId>,
    rows: Vec<ThreadRow>,
    thread_revision: u64,
    content_revision: u64,
    list: ListState,
    pane: Entity<ThreadPane>,
    menu: Option<Menu>,
    menu_closed: Option<(Menu, Instant)>,
    picker: Option<(Entity<EmojiPicker>, Subscription)>,
    sticker_picker: Option<(Entity<StickerPicker>, Subscription)>,
    reacting: Option<MessageId>,
    hovered: Option<MessageId>,
    revealed: HashSet<MessageId>,
    focused_message: Option<MessageId>,
    message_focus: HashMap<MessageId, FocusHandle>,
    flash: Option<MessageId>,
    find_open: bool,
    matches: Vec<String>,
    match_ix: usize,
    search_generation: u64,
    pending_scroll_wire: Option<String>,
    flash_wire: Option<WireId>,
    recorder: Option<OpenRecorder>,
    kept_recorders: HashMap<ChatId, OpenRecorder>,
    playing: Option<Playing>,
    play_turn: u64,
    play_from: Option<(MessageId, f32)>,
    voice_speed: f32,
    ticker: Option<Task<()>>,
    focus: FocusHandle,
    react_menu: Option<MessageId>,
    lightbox: Option<MessageId>,
    video: Option<(MessageId, Entity<VideoPlayer>)>,
    saved: Option<(MessageId, SharedString)>,
    compose: Option<Compose>,
    confirm_delete: Option<MessageId>,
    copied: Option<MessageId>,
    link_choice: Option<(MessageId, usize)>,
    typing_since: Option<Instant>,
    typing_idle: Option<Task<()>>,
    link_preview: Entity<LinkPreviewBar>,
    _subscriptions: Vec<Subscription>,
    pin_menu: Option<MessageId>,
    pin_focus: FocusHandle,
    chat_menu: ChatMenu,
    attach_menu: Entity<AttachMenu>,
    naming: Option<(Entity<InputState>, Subscription)>,
}

enum Compose {
    Reply {
        id: MessageId,
        label: SharedString,
        text: SharedString,
    },
    Edit {
        id: MessageId,
    },
}

impl EventEmitter<ForwardMessage> for Conversation {}

impl EventEmitter<OpenCard> for Conversation {}

impl EventEmitter<OpenInfo> for Conversation {}

impl EventEmitter<OpenMessageInfo> for Conversation {}

impl EventEmitter<MessageContact> for Conversation {}

impl Conversation {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let chat_id = store.read(cx).current_id().cloned();
        let thread_revision = store.read(cx).thread_revision();
        let placeholder = placeholder_for(&store, cx);
        let enter_sends = store.read(cx).settings().enter_sends;
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .submit_on_enter(enter_sends)
                .placeholder(placeholder)
        });
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Search in this chat"));
        let attach_menu = cx.new(AttachMenu::new);
        let link_preview = cx.new(|_| LinkPreviewBar::default());
        let subscriptions = vec![
            cx.observe_in(&store, window, |this, store, window, cx| {
                this.follow_store(window, cx);
                this.follow_video(cx);
                let revision = store.read(cx).thread_revision();
                if this.thread_revision != revision {
                    this.rebuild(cx);
                    this.thread_revision = revision;
                }
                if let Some((id, path)) = store.update(cx, |store, _| store.take_play_request()) {
                    this.start_playback(id, path, cx);
                }
                let revision = store.read(cx).content_revision();
                if this.content_revision != revision {
                    this.content_revision = revision;
                    cx.notify();
                }
            }),
            cx.observe_window_bounds(window, |_, _, cx| cx.notify()),
            cx.observe_keystrokes(|this, _, window, cx| this.follow_focus(window, cx)),
            cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => {
                        this.on_edit(window, cx);
                        this.keep_draft(cx);
                        this.on_typing(cx);
                        this.follow_link(cx);
                        this.redraw_composer(cx);
                    }
                    InputEvent::Blur => {
                        if this.completion.take().is_some() {
                            this.redraw_composer(cx);
                        }
                    }
                    InputEvent::PressEnter { shift: false, .. }
                        if this.store.read(cx).settings().enter_sends =>
                    {
                        this.send(window, cx)
                    }
                    _ => {}
                }
            }),
            cx.observe(&composer, |this, _, cx| this.follow_cursor(cx)),
            cx.subscribe_in(&find, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.search(cx),
                InputEvent::PressEnter { shift, .. } => {
                    this.step_match(if *shift { 1 } else { -1 }, cx)
                }
                _ => {}
            }),
            cx.subscribe_in(&attach_menu, window, |this, _, event: &AttachEvent, window, cx| {
                this.close_attach(window, cx);
                match event {
                    AttachEvent::Picked(AttachChoice::File) => this.pick_file(window, cx),
                    AttachEvent::Picked(choice) => cx.emit(OpenCard(*choice)),
                    AttachEvent::Closed => {}
                }
            }),
            cx.subscribe_in(&link_preview, window, |this, _, _: &LinkPreviewRemoved, window, cx| {
                this.focus_composer(window, cx)
            }),
        ];
        let this = cx.entity();
        let pane = cx.new(|cx| ThreadPane {
            conversation: this.downgrade(),
            _subscription: cx.observe(&this, |_, _, cx| cx.notify()),
        });
        let mut conversation = Self {
            store,
            composer,
            draft: Draft::default(),
            kept_drafts: HashMap::new(),
            pending: HashMap::new(),
            completion: None,
            dismissed_name: None,
            mentioned: Vec::new(),
            find,
            chat_id,
            rows: Vec::new(),
            thread_revision,
            content_revision: 0,
            pane,
            list: ListState::new(0, ListAlignment::Bottom, px(400.)),
            menu: None,
            menu_closed: None,
            picker: None,
            sticker_picker: None,
            reacting: None,
            hovered: None,
            focused_message: None,
            message_focus: HashMap::new(),
            flash: None,
            find_open: false,
            matches: Vec::new(),
            match_ix: 0,
            search_generation: 0,
            pending_scroll_wire: None,
            flash_wire: None,
            recorder: None,
            kept_recorders: HashMap::new(),
            playing: None,
            play_turn: 0,
            play_from: None,
            voice_speed: 1.,
            ticker: None,
            focus: cx.focus_handle(),
            react_menu: None,
            lightbox: None,
            video: None,
            saved: None,
            compose: None,
            confirm_delete: None,
            copied: None,
            revealed: HashSet::new(),
            link_choice: None,
            typing_since: None,
            typing_idle: None,
            link_preview,
            _subscriptions: subscriptions,
            pin_menu: None,
            pin_focus: cx.focus_handle().tab_stop(true).tab_index(0),
            chat_menu: ChatMenu::new(cx),
            attach_menu,
            naming: None,
        };
        let weak = cx.entity().downgrade();
        conversation.list.set_scroll_handler(move |event, _, cx| {
            if event.is_scrolled {
                let near_top = event.visible_range.start < LOAD_OLDER_WITHIN;
                let visible_end = event.visible_range.end;
                weak.update(cx, |this, cx| {
                    let at_bottom = visible_end >= this.rows.len();
                    if near_top {
                        this.store.update(cx, |store, cx| store.load_older(cx));
                    }
                    if at_bottom {
                        this.store.update(cx, |store, cx| store.load_newer(cx));
                    }
                })
                .ok();
            }
        });
        conversation.rebuild(cx);
        let draft = conversation
            .chat_id
            .as_ref()
            .and_then(|id| conversation.store.read(cx).draft(id).cloned());
        if let Some(draft) = draft {
            conversation.set_draft(Draft::typed(&draft), window, cx);
        }
        conversation
    }

    fn keep_draft(&self, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_id.clone().filter(|_| !self.is_editing()) else {
            return;
        };
        let text = self.composer.read(cx).value();
        self.store
            .update(cx, |store, _| store.keep_draft(&chat, text));
    }

    fn redraw_composer(&self, cx: &mut Context<Self>) {
        self.composer.update(cx, |_, cx| cx.notify());
    }

    pub fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |state, cx| state.focus(window, cx));
    }

    fn follow_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.store.read(cx).current_id().cloned();
        if current != self.chat_id {
            self.switch_to(current, window, cx);
        }
    }

    pub fn open(&mut self, id: ChatId, window: &mut Window, cx: &mut Context<Self>) {
        // While editing, the field holds the old message and not the draft of this chat.
        let draft = match self.chat_id.as_ref().filter(|_| self.is_editing()) {
            Some(chat) => self.store.read(cx).draft(chat).cloned().unwrap_or_default(),
            None => self.composer.read(cx).value(),
        };
        self.store
            .update(cx, |store, cx| store.open(id.clone(), draft, cx));
        if self.chat_id.as_ref() != Some(&id) {
            self.switch_to(Some(id), window, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn switch_to(&mut self, id: Option<ChatId>, window: &mut Window, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.chat_id, id.clone());
        let next = id
            .as_ref()
            .and_then(|id| self.store.read(cx).draft(id).cloned())
            .unwrap_or_default();
        let placeholder = placeholder_for(&self.store, cx);
        if let Some(previous) = &previous {
            self.kept_drafts.insert(previous.clone(), std::mem::take(&mut self.draft));
        }
        let draft = id
            .as_ref()
            .and_then(|id| self.kept_drafts.remove(id))
            .filter(|draft| draft.text() == &*next)
            .unwrap_or_else(|| Draft::typed(&next));
        self.set_draft(draft, window, cx);
        self.composer
            .update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
        self.close_find(window, cx);
        self.compose = None;
        self.naming = None;
        self.follow_link(cx);
        self.confirm_delete = None;
        self.pin_menu = None;
        self.copied = None;
        self.hovered = None;
        self.focused_message = None;
        self.message_focus.clear();
        self.lightbox = None;
        self.video = None;
        self.keep_recording(previous, cx);
        self.stop_playback(cx);
        self.menu = None;
        self.picker = None;
        self.sticker_picker = None;
        self.rows.clear();
        self.rebuild(cx);
        self.thread_revision = self.store.read(cx).thread_revision();
        self.list.scroll_to_end();
    }

    /**
     * @name cancel_delete
     * @description Takes back the question whether to delete a message. Returns whether it was asked.
     *
     * @example
     * if conversation.cancel_delete(cx) { return; }
     */
    pub fn cancel_delete(&mut self, cx: &mut Context<Self>) -> bool {
        let asked = self.confirm_delete.take().is_some();
        if asked {
            cx.notify();
        }
        asked
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.menu.take() else {
            return false;
        };
        self.picker = None;
        self.sticker_picker = None;
        self.reacting = None;
        self.menu_closed = Some((menu, Instant::now()));
        cx.notify();
        true
    }

    pub fn remeasure(&self) {
        self.list.remeasure();
    }

    pub fn set_enter_sends(&mut self, enter_sends: bool, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |state, cx| state.set_submit_on_enter(enter_sends, cx));
    }

    pub fn composer_focused(&self, window: &Window, cx: &App) -> bool {
        self.composer.read(cx).focus_handle(cx).is_focused(window)
    }

    pub fn is_find_open(&self) -> bool {
        self.find_open
    }

    pub fn pause_recording(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((recorder, _)) = self.recorder.as_ref().filter(|(recorder, _)| recorder.read(cx).is_live()) else {
            return false;
        };
        recorder.update(cx, |recorder, cx| recorder.pause(cx));
        true
    }

    fn keep_recording(&mut self, previous: Option<ChatId>, cx: &mut Context<Self>) {
        self.pause_recording(cx);
        if let (Some(previous), Some(recorder)) = (previous, self.recorder.take()) {
            self.kept_recorders.insert(previous, recorder);
        }
        match &self.chat_id {
            Some(id) => self.recorder = self.kept_recorders.remove(id),
            None if !self.store.read(cx).linked() => self.kept_recorders.clear(),
            None => {}
        }
    }

    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let keep = this.update(cx, |this, cx| {
                    if let Some(child) = this.playing.as_mut().and_then(|playing| playing.child.as_mut())
                        && !matches!(child.try_wait(), Ok(None))
                    {
                        this.playing = None;
                    }
                    cx.notify();
                    this.playing.as_ref().is_some_and(Playing::running)
                });
                if !keep.unwrap_or(false) {
                    this.update(cx, |this, _| this.ticker = None).ok();
                    break;
                }
            }
        }));
    }

    fn start_playback(&mut self, id: MessageId, path: SharedString, cx: &mut Context<Self>) {
        self.stop_playback(cx);
        let turn = self.play_turn;
        let from = self
            .play_from
            .take()
            .filter(|(wanted, _)| *wanted == id)
            .map_or(0., |(_, from)| from);
        let speed = self.voice_speed;
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move {
                    let audio = decrypt_voice(&path)?;
                    let child = play(audio.clone(), from, speed)?;
                    Ok::<_, String>((audio, child))
                })
                .await;
            this.update(cx, |this, cx| match started {
                Ok((audio, child)) if this.play_turn == turn => {
                    this.playing = Some(Playing {
                        id,
                        audio,
                        child: Some(child),
                        offset: from,
                        since: Some(Instant::now()),
                    });
                    this.ensure_ticker(cx);
                    cx.notify();
                }
                Ok((_, child)) => end_child(Some(child)),
                Err(problem) => this.store.update(cx, |store, cx| store.report_error(problem, cx)),
            })
            .ok();
        })
        .detach();
    }

    fn restart_playback(&mut self, from: f32, cx: &mut Context<Self>) {
        self.play_turn = self.play_turn.wrapping_add(1);
        let turn = self.play_turn;
        let speed = self.voice_speed;
        let Some(playing) = self.playing.as_mut() else {
            return;
        };
        end_child(playing.child.take());
        playing.offset = from;
        playing.since = Some(Instant::now());
        let audio = playing.audio.clone();
        self.ensure_ticker(cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let started = cx
                .background_executor()
                .spawn(async move { play(audio, from, speed) })
                .await;
            this.update(cx, |this, cx| match started {
                Ok(child) if this.play_turn == turn => {
                    if let Some(playing) = this.playing.as_mut() {
                        playing.child = Some(child);
                    }
                }
                Ok(child) => end_child(Some(child)),
                Err(problem) => {
                    if this.play_turn == turn {
                        this.playing = None;
                        cx.notify();
                    }
                    this.store.update(cx, |store, cx| store.report_error(problem, cx));
                }
            })
            .ok();
        })
        .detach();
    }

    fn pause_playback(&mut self, cx: &mut Context<Self>) {
        self.play_turn = self.play_turn.wrapping_add(1);
        let speed = self.voice_speed;
        if let Some(playing) = self.playing.as_mut() {
            playing.offset = playing.position(speed);
            playing.since = None;
            end_child(playing.child.take());
            cx.notify();
        }
    }

    fn stop_playback(&mut self, cx: &mut Context<Self>) {
        self.play_turn = self.play_turn.wrapping_add(1);
        if let Some(playing) = self.playing.take() {
            end_child(playing.child);
            cx.notify();
        }
    }

    fn toggle_playback(&mut self, id: MessageId, cx: &mut Context<Self>) {
        let current = self.playing.as_ref().filter(|p| p.id == id).map(|p| (p.running(), p.offset));
        match current {
            Some((true, _)) => return self.pause_playback(cx),
            Some((false, from)) => return self.restart_playback(from, cx),
            None => {}
        }
        self.store
            .update(cx, |store, cx| store.download(id, AfterDownload::Play, cx));
        if let Some((id, path)) = self.store.update(cx, |store, _| store.take_play_request()) {
            self.start_playback(id, path, cx);
        }
        cx.notify();
    }

    fn seek_voice(&mut self, id: MessageId, to: f32, cx: &mut Context<Self>) {
        let to = to.max(0.);
        let running = self.playing.as_ref().filter(|p| p.id == id).map(Playing::running);
        match running {
            Some(true) => self.restart_playback(to, cx),
            Some(false) => {
                if let Some(playing) = self.playing.as_mut() {
                    playing.offset = to;
                }
                cx.notify();
            }
            None => {
                self.play_from = Some((id, to));
                self.toggle_playback(id, cx);
            }
        }
    }

    fn skip_voice(&mut self, id: MessageId, by: f32, length: f32, cx: &mut Context<Self>) {
        let speed = self.voice_speed;
        let Some(at) = self.playing.as_ref().filter(|p| p.id == id).map(|p| p.position(speed)) else {
            return;
        };
        self.seek_voice(id, (at + by).min(length), cx);
    }

    fn change_voice_speed(&mut self, cx: &mut Context<Self>) {
        let at = self
            .playing
            .as_ref()
            .filter(|p| p.running())
            .map(|p| p.position(self.voice_speed));
        self.voice_speed = next_speed(self.voice_speed);
        match at {
            Some(at) => self.restart_playback(at, cx),
            None => cx.notify(),
        }
    }

    pub fn start_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_id.clone() else {
            return;
        };
        window.focus(&self.focus, cx);
        if let Some((recorder, _)) = &self.recorder {
            recorder.update(cx, |recorder, cx| recorder.toggle(cx));
            return;
        }
        self.stop_playback(cx);
        let recorder = cx.new(|cx| Recorder::new(self.store.clone(), cx));
        let events = cx.subscribe_in(&recorder, window, move |this, recorder, event, window, cx| match event {
            RecorderEvent::Send => this.send_recording(chat.clone(), recorder.clone(), cx),
            RecorderEvent::Deleted => {
                this.drop_recorder(&chat, cx);
                this.focus_composer(window, cx);
            }
        });
        self.recorder = Some((recorder, events));
        cx.notify();
    }

    fn drop_recorder(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        if self.chat_id.as_ref() == Some(chat) {
            self.recorder = None;
        } else {
            self.kept_recorders.remove(chat);
        }
        cx.notify();
    }

    fn send_recording(&mut self, chat: ChatId, recorder: Entity<Recorder>, cx: &mut Context<Self>) {
        let Some((samples, note)) = recorder.update(cx, |recorder, cx| recorder.prepare(cx)) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let saved = cx.background_executor().spawn(async move { save_recording(&samples) }).await;
            this.update(cx, |this, cx| match saved {
                Ok(path) => {
                    this.drop_recorder(&chat, cx);
                    this.store
                        .update(cx, |store, cx| {
                            let details = FileDetails {
                                voice: Some(note),
                                ..Default::default()
                            };
                            store.send_file(&chat, &path, details, cx)
                        });
                    if this.chat_id.as_ref() == Some(&chat) {
                        this.list.scroll_to_end();
                    }
                }
                Err(problem) => {
                    recorder.update(cx, |recorder, cx| recorder.send_failed(cx));
                    this.store.update(cx, |store, cx| {
                        store.report_error(format!("The voice note was not sent: {problem}"), cx)
                    });
                }
            })
            .ok();
        })
        .detach();
    }

    fn toggle_attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(Menu::Attach, cx);
        if self.menu == Some(Menu::Attach) {
            self.attach_menu.update(cx, |menu, cx| menu.focus_first(window, cx));
        }
    }

    pub fn close_attach(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu != Some(Menu::Attach) {
            return false;
        }
        if self.attach_menu.read(cx).has_focus(window, cx) {
            self.focus_composer(window, cx);
        }
        self.close_menu(cx)
    }

    pub fn show_newest(&self, cx: &mut Context<Self>) {
        self.list.scroll_to_end();
        self.redraw_thread(cx);
    }

    pub fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_attach(window, cx);
        let Some(chat) = self.chat_id.clone() else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.add_files(chat, paths, window, cx)).ok();
        })
        .detach();
    }

    fn add_files(&mut self, chat: ChatId, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let found = cx.background_executor().spawn(async move {
            match crate::security::data_key() {
                Ok(key) => paths.iter().map(|path| PendingFile::inspect(path, &key)).collect(),
                Err(error) => vec![Err(format!("Could not read the files: {error}"))],
            }
        });
        self.hold_files(chat, found, window, cx);
    }

    fn drop_files(&mut self, dropped: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat_id.clone() {
            self.add_files(chat, dropped.paths().to_vec(), window, cx);
        }
    }

    fn paste_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(chat), Some(clipboard)) = (self.chat_id.clone(), cx.read_from_clipboard()) else {
            return;
        };
        let mut paths = Vec::new();
        let mut image = None;
        let mut has_text = false;
        for entry in clipboard.into_entries() {
            match entry {
                ClipboardEntry::ExternalPaths(files) => paths.extend(files.paths().iter().cloned()),
                ClipboardEntry::Image(found) if can_paste(found.format) => image = Some(found),
                ClipboardEntry::Image(_) => {}
                ClipboardEntry::String(_) => has_text = true,
            }
        }
        if !paths.is_empty() {
            cx.stop_propagation();
            self.add_files(chat, paths, window, cx);
            return;
        }
        let Some(image) = image.filter(|_| !has_text) else {
            return;
        };
        cx.stop_propagation();
        let found = cx.background_executor().spawn(async move {
            let file = crate::security::data_key()
                .map_err(|error| format!("Could not paste the image: {error}"))
                .and_then(|key| PendingFile::from_clipboard(&image, &crate::wa::media_dir(), &key));
            vec![file]
        });
        self.hold_files(chat, found, window, cx);
    }

    fn hold_files(
        &mut self,
        chat: ChatId,
        found: Task<Vec<Result<PendingFile, String>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                for file in found {
                    match file {
                        Ok(file) => this.pending.entry(chat.clone()).or_default().push(file),
                        Err(problem) => this.store.update(cx, |store, cx| store.report_error(problem, cx)),
                    }
                }
                this.follow_link(cx);
                if this.chat_id.as_ref() == Some(&chat) {
                    this.focus_composer(window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn pending_files(&self) -> &[PendingFile] {
        self.chat_id
            .as_ref()
            .and_then(|chat| self.pending.get(chat))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn remove_file(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(files) = self.chat_id.as_ref().and_then(|chat| self.pending.get_mut(chat))
            && ix < files.len()
        {
            files.remove(ix).discard();
        }
        self.follow_link(cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn send_files(&mut self, files: Vec<PendingFile>, caption: SharedString, reply: Option<MessageId>, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_id.clone() else {
            return;
        };
        let mut first = Some(FileDetails {
            voice: None,
            caption,
            reply,
        });
        self.store.update(cx, |store, cx| {
            for file in files {
                store.send_file(&chat, &file.path, first.take().unwrap_or_default(), cx);
            }
        });
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find_open {
            return;
        }
        self.find_open = false;
        self.matches.clear();
        self.match_ix = 0;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.pending_scroll_wire = None;
        self.find
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(chat) = store.current() else {
            self.rows.clear();
            self.list.reset(0);
            self.pending_scroll_wire = None;
            return;
        };
        let mut rows = Vec::new();
        let mut day = None;
        let mut ix = 0;
        while ix < chat.messages.len() {
            let first = &chat.messages[ix];
            let date = first.sent_at.date();
            if day != Some(date) {
                day = Some(date);
                rows.push(ThreadRow::Day(date));
            }
            let minute = (first.sent_at.hour(), first.sent_at.minute());
            let start = ix;
            while ix < chat.messages.len() {
                let next = &chat.messages[ix];
                if next.sender != first.sender
                    || next.sent_at.date() != date
                    || (next.sent_at.hour(), next.sent_at.minute()) != minute
                    || matches!(next.media, Media::Notice(_))
                        != matches!(first.media, Media::Notice(_))
                {
                    break;
                }
                ix += 1;
            }
            rows.push(ThreadRow::Turn {
                start,
                end: ix,
                first: first.id,
            });
        }
        if chat.typing {
            rows.push(ThreadRow::Typing);
        }
        let target_row = self.pending_scroll_wire.as_ref().and_then(|wire_id| {
            let position = chat.messages.iter().position(|message| {
                message.wire_id.as_ref().is_some_and(|wire| wire.as_ref() == wire_id)
            })?;
            rows.iter().position(|row| matches!(row, ThreadRow::Turn { start, end, .. } if (*start..*end).contains(&position)))
        });
        let flash = self.flash_wire.as_ref().and_then(|wire_id| {
            chat.messages
                .iter()
                .find(|message| message.wire_id.as_ref() == Some(wire_id))
                .map(|message| message.id)
        });
        self.show_rows(rows);
        if let Some(row) = target_row {
            self.list.scroll_to_reveal_item(row);
            self.pending_scroll_wire = None;
        }
        if let Some(id) = flash {
            self.flash_wire = None;
            self.flash_message(id, cx);
        }
    }

    fn show_rows(&mut self, rows: Vec<ThreadRow>) {
        let old = std::mem::replace(&mut self.rows, rows);
        let rows = &self.rows;
        if old.is_empty() || rows.is_empty() {
            self.list.reset(rows.len());
            return;
        }
        let same = |(old, new): &(&ThreadRow, &ThreadRow)| old.is_same_item(new);
        let before = old.iter().zip(rows).take_while(same).count();
        let after = old[before..]
            .iter()
            .rev()
            .zip(rows[before..].iter().rev())
            .take_while(same)
            .count();
        for ix in 0..before {
            if old[ix].length() != rows[ix].length() {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
        for back in 1..=after {
            if old[old.len() - back].length() != rows[rows.len() - back].length() {
                self.list.remeasure_items(old.len() - back..old.len() - back + 1);
            }
        }
        let (removed, added) = (old.len() - before - after, rows.len() - before - after);
        if removed > 0 || added > 0 {
            self.list.splice(before..before + removed, added);
        }
    }

    fn on_typing(&mut self, cx: &mut Context<Self>) {
        let empty = self.composer.read(cx).value().trim().is_empty();
        if empty {
            if self.typing_since.take().is_some() {
                self.store.update(cx, |store, _| store.set_typing(false));
            }
            return;
        }
        let stale = self
            .typing_since
            .is_none_or(|since| since.elapsed() > TYPING_REFRESH);
        if stale {
            self.typing_since = Some(Instant::now());
            self.store.update(cx, |store, _| store.set_typing(true));
            self.typing_idle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TYPING_IDLE).await;
                this.update(cx, |this, cx| {
                    if this.typing_since.take().is_some() {
                        this.store.update(cx, |store, _| store.set_typing(false));
                    }
                })
                .ok();
            }));
        }
    }

    fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        if self.menu == Some(menu) {
            self.close_menu(cx);
            return;
        }
        let just_closed = self
            .menu_closed
            .is_some_and(|(closed, at)| closed == menu && at.elapsed() < MENU_REOPEN_GUARD);
        if just_closed {
            self.menu_closed = None;
            return;
        }
        self.picker = None;
        self.sticker_picker = None;
        self.menu = Some(menu);
        cx.notify();
    }

    pub fn toggle_stickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_id.is_none() || self.recorder.is_some() {
            return;
        }
        self.toggle_menu(Menu::Stickers, cx);
        if self.menu != Some(Menu::Stickers) {
            self.focus_composer(window, cx);
            return;
        }
        let store = self.store.clone();
        let picker = cx.new(|cx| StickerPicker::new(store, window, cx));
        let events = cx.subscribe_in(&picker, window, |this, picker, event: &StickerEvent, window, cx| match event {
            StickerEvent::Picked(path) => {
                let path = path.clone();
                let reply = match &this.compose {
                    Some(Compose::Reply { id, .. }) => Some(*id),
                    _ => None,
                };
                if reply.is_some() {
                    this.compose = None;
                }
                this.store.update(cx, |store, cx| store.send_sticker(path, reply, cx));
                this.show_newest(cx);
                this.close_menu(cx);
                this.focus_composer(window, cx);
            }
            StickerEvent::Closed => {
                // A click into another field closes the picker too, and the cursor belongs there then.
                let focused = picker.read(cx).is_focused(window, cx);
                this.close_menu(cx);
                if focused {
                    this.focus_composer(window, cx);
                }
            }
        });
        self.sticker_picker = Some((picker, events));
    }

    pub fn toggle_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_id.is_none() || self.recorder.is_some() {
            return;
        }
        self.toggle_menu(Menu::Emoji, cx);
        if self.menu != Some(Menu::Emoji) {
            self.focus_composer(window, cx);
            return;
        }
        self.open_picker(None, window, cx);
    }

    fn react_with_any(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_id.is_none() || self.recorder.is_some() {
            return;
        }
        self.react_menu = None;
        self.menu = Some(Menu::Emoji);
        self.menu_closed = None;
        self.open_picker(Some(id), window, cx);
        cx.notify();
    }

    fn open_picker(&mut self, reacting: Option<MessageId>, window: &mut Window, cx: &mut Context<Self>) {
        let recent = self.store.read(cx).settings().recent_emoji.clone();
        let picker = cx.new(|cx| EmojiPicker::new(recent, window, cx));
        let events = cx.subscribe_in(&picker, window, |this, picker, event, window, cx| match event {
            PickerEvent::Picked(glyph) => match this.reacting {
                Some(id) => {
                    let glyph = *glyph;
                    this.remember_emoji(glyph, cx);
                    this.store.update(cx, |store, cx| store.react(id, glyph, cx));
                    this.close_menu(cx);
                    this.focus_composer(window, cx);
                }
                None => this.insert_emoji(*glyph, window, cx),
            },
            PickerEvent::Closed => {
                let focused = picker.read(cx).is_focused(window, cx);
                this.close_menu(cx);
                if focused {
                    this.focus_composer(window, cx);
                }
            }
        });
        self.picker = Some((picker, events));
        self.reacting = reacting;
    }

    fn set_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let text = draft.text().to_string();
        self.draft = draft;
        self.completion = None;
        self.dismissed_name = None;
        self.mentioned.clear();
        self.composer
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.follow_link(cx);
    }

    pub fn follow_link(&mut self, cx: &mut Context<Self>) {
        let wanted = !self.is_editing()
            && self.pending_files().is_empty()
            && self.store.read(cx).settings().link_previews;
        let text = if wanted { self.composer.read(cx).value() } else { SharedString::default() };
        let chat = self.chat_id.clone();
        self.link_preview.update(cx, |preview, cx| preview.follow(chat, &text, cx));
    }

    pub fn remove_link_preview(&mut self, cx: &mut Context<Self>) -> bool {
        self.recorder.is_none() && self.link_preview.update(cx, |preview, cx| preview.remove(cx))
    }

    fn on_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let composer = self.composer.read(cx);
            (composer.value(), composer.cursor())
        };
        let replacement = match self.draft.update(&text, cursor) {
            Some(typed) if typed.is_whitespace() && self.store.read(cx).settings().convert_smileys => {
                self.draft.smiley_before(cursor)
            }
            Some(':') => self.draft.name_before(cursor),
            _ => None,
        };
        if let Some(Replacement { range, glyph }) = replacement {
            self.completion = None;
            self.replace_text(range, glyph, cursor, window, cx);
            return;
        }
        let in_group = self.store.read(cx).current().is_some_and(|chat| chat.group);
        if let Some((range, query)) = mention_query(&text, cursor).filter(|_| in_group) {
            if self.dismissed_name == Some(range.start) {
                return;
            }
            let members: Vec<Member> = search_members(self.store.read(cx).members(), query, NAME_MATCHES)
                .into_iter()
                .cloned()
                .collect();
            self.completion = (!members.is_empty()).then_some(Completion {
                range,
                choices: Choices::Members(members),
                selected: 0,
            });
            return;
        }
        let Some(token) = self.draft.token(cursor) else {
            self.completion = None;
            self.dismissed_name = None;
            return;
        };
        if self.dismissed_name == Some(token.range.start) {
            return;
        }
        let matches = emoji::search(&token.query, NAME_MATCHES);
        self.completion = (!matches.is_empty()).then_some(Completion {
            range: token.range,
            choices: Choices::Emoji(matches),
            selected: 0,
        });
    }

    fn replace_text(
        &mut self,
        range: Range<usize>,
        glyph: &str,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = range.start + glyph.len() + cursor.saturating_sub(range.end);
        self.composer.update(cx, |state, cx| {
            let text = state.value();
            let start = text[..range.start].encode_utf16().count();
            let end = start + text[range].encode_utf16().count();
            state.replace_text_in_range(Some(start..end), glyph, window, cx);
            state.set_selected_range(cursor..cursor, cx);
        });
    }

    fn follow_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(completion) = &self.completion else {
            return;
        };
        let cursor = self.composer.read(cx).cursor();
        if cursor <= completion.range.start || cursor > completion.range.end {
            self.completion = None;
            self.redraw_composer(cx);
        }
    }

    fn step_name(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(completion) = &mut self.completion else {
            return;
        };
        let count = completion.choices.len();
        completion.selected = (completion.selected + if down { 1 } else { count - 1 }) % count;
        cx.stop_propagation();
        self.redraw_composer(cx);
    }

    fn pick_name(&mut self, ix: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(completion) = self.completion.take() else {
            return;
        };
        cx.stop_propagation();
        let ix = ix.unwrap_or(completion.selected);
        let cursor = completion.range.end;
        match completion.choices {
            Choices::Emoji(matches) => {
                if let Some(picked) = matches.get(ix) {
                    self.replace_text(completion.range, picked.glyph, cursor, window, cx);
                    self.remember_emoji(picked.glyph, cx);
                }
            }
            Choices::Members(members) => {
                if let Some(picked) = members.into_iter().nth(ix) {
                    let insert = format!("@{} ", picked.name);
                    self.replace_text(completion.range, &insert, cursor, window, cx);
                    if !self.mentioned.iter().any(|member| member.jid == picked.jid) {
                        self.mentioned.push(picked);
                    }
                }
            }
        }
        cx.notify();
    }

    fn dismiss_names(&mut self, cx: &mut Context<Self>) {
        if let Some(completion) = self.completion.take() {
            self.dismissed_name = Some(completion.range.start);
            cx.stop_propagation();
            self.redraw_composer(cx);
        }
    }

    fn remember_emoji(&mut self, glyph: &'static str, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            if store.settings().recent_emoji.first().is_none_or(|recent| recent != glyph) {
                store.update_settings(|settings| settings.remember_emoji(glyph), cx);
            }
        });
    }

    fn ready(&self, cx: &App) -> bool {
        let has_text = !self.composer.read(cx).value().trim().is_empty();
        self.chat_id.is_some() && (has_text || (!self.is_editing() && !self.pending_files().is_empty()))
    }

    fn is_editing(&self) -> bool {
        matches!(self.compose, Some(Compose::Edit { .. }))
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (mut text, cursor) = {
            let composer = self.composer.read(cx);
            (composer.value(), composer.cursor())
        };
        if self.store.read(cx).settings().convert_smileys {
            self.draft.update(&text, cursor);
            text = self.draft.convert().into();
        }
        self.store.update(cx, |store, _| store.set_typing(false));
        self.typing_since = None;
        let files = match &self.chat_id {
            Some(chat) if !self.is_editing() => self.pending.remove(chat).unwrap_or_default(),
            _ => Vec::new(),
        };
        let reply = match self.compose.take() {
            Some(Compose::Edit { id }) => {
                self.store.update(cx, |store, cx| store.edit(id, text, cx));
                self.finish_send(window, cx);
                return;
            }
            Some(Compose::Reply { id, .. }) => Some(id),
            None => None,
        };
        let sent = if files.is_empty() {
            let mentions = std::mem::take(&mut self.mentioned);
            let link = self.link_preview.update(cx, |preview, _| preview.take(&text));
            self.store.update(cx, |store, cx| store.send(text, reply, mentions, link, cx))
        } else {
            self.send_files(files, text, reply, cx);
            true
        };
        if sent {
            self.finish_send(window, cx);
        }
    }

    fn finish_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_draft(Draft::default(), window, cx);
        self.keep_draft(cx);
        self.list.scroll_to_end();
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn jump_to(&mut self, target: WireId, cx: &mut Context<Self>) {
        let found = self.store.read(cx).current().and_then(|chat| {
            chat.messages
                .iter()
                .find(|m| m.wire_id.as_ref() == Some(&target))
                .map(|m| m.id)
        });
        let Some(id) = found else {
            return;
        };
        let Some(row) = self.row_of(id, cx) else {
            return;
        };
        self.list.scroll_to_reveal_item(row);
        self.flash_message(id, cx);
    }

    /**
     * @name show_message
     * @description Scrolls the open chat to a message, loading the history around it when it is not shown yet.
     *
     * @example
     * conversation.show_message(wire_id, cx);
     */
    pub fn show_message(&mut self, wire_id: String, cx: &mut Context<Self>) {
        let target: WireId = wire_id.clone().into();
        if self.row_of_wire(&wire_id, cx).is_some() {
            self.jump_to(target, cx);
            return;
        }
        self.flash_wire = Some(target);
        self.pending_scroll_wire = Some(wire_id.clone());
        self.store.update(cx, |store, cx| store.seek_message(wire_id, cx));
    }

    fn flash_message(&mut self, id: MessageId, cx: &mut Context<Self>) {
        self.flash = Some(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH_FOR).await;
            this.update(cx, |this, cx| {
                if this.flash == Some(id) {
                    this.flash = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn row_of(&self, id: MessageId, cx: &App) -> Option<usize> {
        let chat = self.store.read(cx).current()?;
        let position = chat.messages.iter().position(|message| message.id == id)?;
        self.rows.iter().position(|row| {
            matches!(row, ThreadRow::Turn { start, end, .. } if (*start..*end).contains(&position))
        })
    }

    fn row_of_wire(&self, wire_id: &str, cx: &App) -> Option<usize> {
        let chat = self.store.read(cx).current()?;
        let position = chat.messages.iter().position(|message| {
            message.wire_id.as_ref().is_some_and(|wire| wire.as_ref() == wire_id)
        })?;
        self.rows.iter().position(|row| {
            matches!(row, ThreadRow::Turn { start, end, .. } if (*start..*end).contains(&position))
        })
    }

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = true;
        self.find.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.find.read(cx).value().trim().to_string();
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        self.matches.clear();
        self.match_ix = 0;
        self.pending_scroll_wire = None;
        if query.is_empty() {
            cx.notify();
            return;
        }
        let Some(chat_id) = self.chat_id.clone() else {
            cx.notify();
            return;
        };
        let chat = chat_id.to_string();
        let search_query = query.clone();
        let path = self.store.read(cx).database_path().to_path_buf();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let current = this
                .update(cx, |this, _| {
                    this.search_generation == generation && this.chat_id.as_ref() == Some(&chat_id)
                })
                .unwrap_or(false);
            if !current {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::db::read(&path, |db| crate::db::search_messages(db, &chat, &search_query))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.search_generation != generation
                    || this.chat_id.as_ref() != Some(&chat_id)
                    || this.find.read(cx).value().trim() != query
                {
                    return;
                }
                match result {
                    Ok(matches) => this.matches = matches,
                    Err(error) => log::error!("could not search the chat history: {error}"),
                }
                this.match_ix = this.matches.len().saturating_sub(1);
                this.reveal_match(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn step_match(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        let len = self.matches.len() as isize;
        self.match_ix = ((self.match_ix as isize + step + len) % len) as usize;
        self.reveal_match(cx);
        cx.notify();
    }

    fn reveal_match(&mut self, cx: &mut Context<Self>) {
        let Some(wire_id) = self.matches.get(self.match_ix).cloned() else {
            return;
        };
        if let Some(row) = self.row_of_wire(&wire_id, cx) {
            self.list.scroll_to_reveal_item(row);
            return;
        }
        self.pending_scroll_wire = Some(wire_id.clone());
        self.store.update(cx, |store, cx| store.seek_message(wire_id, cx));
    }

    fn insert_emoji(&mut self, emoji: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |state, cx| state.insert(emoji, window, cx));
        self.remember_emoji(emoji, cx);
        self.close_menu(cx);
        self.focus_composer(window, cx);
    }

    fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let row = match self.rows.get(ix).copied() {
            Some(ThreadRow::Day(date)) => column()
                .pt(px(if ix == 0 { 20. } else { 14. }))
                .pb(px(10.))
                .child(day_separator(date))
                .into_any_element(),
            Some(ThreadRow::Turn { start, end, .. }) => {
                let ids: Vec<MessageId> = self
                    .store
                    .read(cx)
                    .current()
                    .map(|chat| chat.messages.iter().take(end).skip(start).map(|m| m.id).collect())
                    .unwrap_or_default();
                for id in ids {
                    self.message_focus
                        .entry(id)
                        .or_insert_with(|| cx.focus_handle().tab_stop(true).tab_index(0));
                }
                let store = self.store.read(cx);
                let Some(chat) = store.current() else {
                    return div().into_any_element();
                };
                let group = chat.group;
                let len = chat.messages.len();
                let messages = chat.messages[start.min(len)..end.min(len)].to_vec();
                let last = ix + 1 == self.rows.len();
                column()
                    .pb(px(if last { 18. } else { 8. }))
                    .child(self.render_turn(messages, group, window, cx))
                    .into_any_element()
            }
            Some(ThreadRow::Typing) => column()
                .pb(px(18.))
                .child(
                    div().flex().child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(BUBBLE_RADIUS))
                            .bg(themed_rgb(BUBBLE_IN))
                            .text_color(themed_rgb(tertiary()))
                            .child("typing…"),
                    ),
                )
                .into_any_element(),
            None => div().into_any_element(),
        };
        div().w_full().child(row).into_any_element()
    }

    fn render_turn(&self, messages: Vec<Message>, group: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(first) = messages.first() else {
            return div().into_any_element();
        };
        if matches!(first.media, Media::Notice(_)) {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .children(messages.iter().map(notice_line))
                .into_any_element();
        }
        let out = first.sender.is_me();
        let with_avatar = group && !out;
        let label = first.sender.label();
        let tint_key = first
            .sender_jid
            .clone()
            .unwrap_or_else(|| label.clone());
        let count = messages.len();
        let mut bubbles = Vec::with_capacity(count);
        for (ix, message) in messages.into_iter().enumerate() {
            let position = Position {
                first: ix == 0,
                last: ix + 1 == count,
                out,
                show_name: with_avatar && ix == 0,
            };
            bubbles.push(self.render_message(message, position, window, cx).into_any_element());
        }
        div()
            .flex()
            .items_end()
            .gap(px(8.))
            .when(out, |el| el.justify_end())
            .when(with_avatar, |el| {
                el.child(
                    div()
                        .flex_none()
                        .mb(px(2.))
                        .child(avatar(crate::model::initials(&label), crate::model::tint_for(&tint_key), 28.)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .min_w(px(0.))
                    .flex_1()
                    .when(out, |el| el.items_end())
                    .when(!out, |el| el.items_start())
                    .children(bubbles),
            )
            .into_any_element()
    }

    fn render_message(&self, message: Message, position: Position, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let out = position.out;
        let id = message.id;
        let hidden = message.revoked && !self.revealed.contains(&id);
        let kept = message.revoked && (!message.text.is_empty() || !matches!(message.media, Media::None));
        let fill = if out { BUBBLE_OUT } else { BUBBLE_IN };
        let nest = if out { NEST_OUT } else { NEST_IN };
        let query = if self.find_open {
            self.find.read(cx).value().trim().to_string()
        } else {
            String::new()
        };
        let current_match = self.matches.get(self.match_ix).is_some_and(|wire_id| {
            message.wire_id.as_ref().is_some_and(|wire| wire.as_ref() == wire_id)
        });
        let flashing = self.flash == Some(id);
        let sticker = matches!(message.media, Media::Sticker) && !hidden;
        let visual = matches!(message.media, Media::Photo | Media::Video { .. })
            && message.attachment.is_some()
            && !hidden;
        let inset = if visual { 8. } else { 0. };
        let failed = message.delivery == Delivery::Failed && out;

        let meta = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .ml_auto()
            .pl(px(10.))
            .text_size(text_px(11.))
            .line_height(text_px(16.))
            .text_color(themed_rgb(tertiary()))
            .when(message.revoked && !hidden, |el| el.child("Deleted"))
            .when(message.edited, |el| el.child("Edited"))
            .when(message.starred && !message.revoked, |el| el.child(icon("star-filled", 11., tertiary())))
            .child(message.sent_at.format("%H:%M").to_string())
            .when(out, |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("status-{id}")))
                        .flex()
                        .items_center()
                        .when(failed, |el| {
                            pressable(el, Role::Button, "Not sent, try again")
                                .cursor_pointer()
                                .rounded(px(4.))
                                .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
                                .tooltip(|window, cx| Tooltip::new("Not sent. Click to try again.").build(window, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.store.update(cx, |store, cx| store.retry(id, cx));
                                }))
                        })
                        .child(tick(message.delivery)),
                )
            });

        let mut body = div().flex().flex_col().gap(px(5.)).min_w(px(0.));
        if position.show_name {
            body = body.child(
                div()
                    .px(px(inset))
                    .pt(px(if visual { 4. } else { 0. }))
                    .text_size(text_px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(match &message.sender {
                        Sender::Contact(name) => member_color(name),
                        Sender::Me => themed_rgb(PRIMARY),
                    })
                    .child(message.sender.label()),
            );
        }
        if let Some(quote) = message.quote.clone().filter(|_| !hidden) {
            let name_color = match &quote.sender {
                Sender::Me => themed_rgb(PRIMARY),
                Sender::Contact(name) => member_color(name),
            };
            let card = div()
                .id(SharedString::from(format!("quote-{id}")))
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(9.))
                .bg(themed_rgb(nest))
                .text_size(text_px(12.5))
                .line_height(text_px(17.))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(name_color).child(quote.sender.label()))
                .child(div().truncate().text_color(themed_rgb(SECONDARY)).child(quote.text));
            body = body.child(match quote.target {
                Some(target) => pressable(card, Role::Button, format!("Show the quoted message from {}", quote.sender.label()))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx)))
                    .into_any_element(),
                None => card.into_any_element(),
            });
        }
        if !matches!(message.media, Media::None | Media::Unsupported) && !hidden {
            body = body.child(self.render_media(&message, nest, window, cx));
        }
        let Formatted { text: shown, marks } = if hidden {
            Formatted::default()
        } else {
            formatting::format(&message.text)
        };
        let links = find_links(&shown);
        if let Some(link) = message.link.clone().filter(|_| !hidden) {
            let target: Option<SharedString> = links
                .first()
                .map(|range| shown[range.clone()].to_string().into())
                .or_else(|| (!link.domain.is_empty()).then(|| format!("https://{}", link.domain).into()));
            let card = div()
                .id(SharedString::from(format!("preview-{id}")))
                .w_full()
                .rounded(px(9.))
                .bg(themed_rgb(nest))
                .px(px(10.))
                .py(px(8.))
                .text_size(text_px(12.5))
                .line_height(text_px(17.))
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(link.title.clone()))
                .when(!link.description.is_empty(), |el| {
                    el.child(div().truncate().text_color(themed_rgb(SECONDARY)).child(link.description))
                })
                .when(!link.domain.is_empty(), |el| {
                    el.child(div().text_size(text_px(11.5)).text_color(themed_rgb(tertiary())).child(link.domain))
                });
            body = body.child(match target {
                Some(target) => pressable(card, Role::Link, format!("Open {}", link.title))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let target = target.clone();
                        this.store.update(cx, |store, cx| store.open_outside(target, cx));
                    }))
                    .into_any_element(),
                None => card.into_any_element(),
            });
        }
        let text: Option<AnyElement> = if hidden {
            Some(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .child(div().text_color(themed_rgb(tertiary())).child("This message was deleted"))
                    .when(kept, |el| {
                        el.child(
                            text_button(SharedString::from(format!("show-deleted-{id}")), "Show deleted message", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.revealed.insert(id);
                                    this.redraw_thread(cx);
                                })),
                        )
                    })
                    .into_any_element(),
            )
        } else if !message.text.is_empty() {
            let ranges = if query.is_empty() { Vec::new() } else { find_ranges(&shown, &query) };
            let chosen = self.link_choice.filter(|(message, _)| *message == id).map(|(_, ix)| ix);
            let mono = Theme::global(cx).mono_font_family.clone();
            let code: Vec<(Range<usize>, SharedString)> = marks
                .iter()
                .filter(|(_, mark)| *mark == Mark::Code)
                .map(|(range, _)| (range.clone(), mono.clone()))
                .collect();
            let mentions = mention_ranges(&shown, &message.mentions);
            let highlights = text_highlights(&links, &ranges, &marks, &mentions, chosen, current_match);
            let urls: Vec<SharedString> = links.iter().map(|range| shown[range.clone()].to_string().into()).collect();
            let styled = StyledText::new(shown)
                .with_highlights(highlights)
                .with_font_family_overrides(code);
            Some(if links.is_empty() {
                styled.into_any_element()
            } else {
                self.render_links(id, links.clone(), urls, chosen, styled, cx).into_any_element()
            })
        } else if matches!(message.media, Media::Unsupported) {
            let line = message.media.summary().unwrap_or_default();
            Some(div().text_color(themed_rgb(tertiary())).child(line).into_any_element())
        } else {
            None
        };
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .justify_end()
                .px(px(inset))
                .pb(px(if visual { 3. } else { 0. }))
                .text_size(text_px(14.))
                .line_height(text_px(20.))
                .when_some(text, |el, text| el.child(div().min_w(px(0.)).child(text)))
                .child(meta),
        );

        let small = px(BUBBLE_TIGHT);
        let large = px(BUBBLE_RADIUS);
        let (near_top, near_bottom) = (
            if position.first { large } else { small },
            if position.last { large } else { small },
        );
        let bubble = div()
            .max_w(px(BUBBLE_MAX))
            .min_w(px(0.))
            .when(!sticker && !visual, |el| el.px(px(12.)).py(px(7.)))
            .when(visual, |el| el.p(px(4.)))
            .when(!sticker, |el| el.bg(themed_rgb(if flashing { FOCUS } else { fill })))
            .when(sticker && flashing, |el| el.bg(themed_rgb(FOCUS)))
            .when(out, |el| {
                el.rounded_tl(large)
                    .rounded_bl(large)
                    .rounded_tr(near_top)
                    .rounded_br(near_bottom)
            })
            .when(!out, |el| {
                el.rounded_tr(large)
                    .rounded_br(large)
                    .rounded_tl(near_top)
                    .rounded_bl(near_bottom)
            })
            .child(body);

        let group = SharedString::from(format!("msg-{id}"));
        let has_actions = !message.revoked && (message.wire_id.is_some() || !message.text.is_empty());
        let picker_open = self.react_menu == Some(id);
        let set = ActionSet::of(&message);
        let active = picker_open
            || self.hovered == Some(id)
            || self.focused_message == Some(id)
            || self.confirm_delete == Some(id)
            || self.copied == Some(id)
            || self.pin_menu == Some(id);
        let actions = has_actions.then(|| {
            if active {
                self.hover_actions(&message, set, group.clone(), picker_open || self.pin_menu == Some(id), cx).into_any_element()
            } else {
                div().flex_none().w(px(set.width())).h(px(ACTION_SIZE)).into_any_element()
            }
        });
        let focus = self.message_focus.get(&id).cloned();
        let summary = if message.revoked {
            SharedString::from("This message was deleted")
        } else if message.text.is_empty() {
            message.media.summary().unwrap_or_default()
        } else {
            message.text.clone()
        };
        let mut line: Vec<AnyElement> = Vec::with_capacity(2);
        line.push(bubble.into_any_element());
        if let Some(actions) = actions {
            if out {
                line.insert(0, actions);
            } else {
                line.push(actions);
            }
        }
        let reactions = (!message.reactions.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .mt(px(-4.))
                .px(px(6.))
                .children(message.reactions.iter().map(|reaction| {
                    let emoji = reaction.emoji.clone();
                    pressable(
                        div().id(SharedString::from(format!("reaction-{id}-{emoji}"))),
                        Role::Button,
                        format!("{emoji}, {}", reaction.count),
                    )
                        .aria_toggled(if reaction.mine { Toggled::True } else { Toggled::False })
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .bg(themed_rgb(if reaction.mine { FOCUS } else { NEST_IN }))
                        .border_1()
                        .border_color(themed_rgb(SHEET))
                        .cursor_pointer()
                        .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                        .text_size(text_px(12.5))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.react(id, &emoji, cx));
                        }))
                        .child(div().font_family(EMOJI_FONT).child(reaction.emoji.clone()))
                        .when(reaction.count > 1, |el| {
                            el.child(div().text_color(themed_rgb(SECONDARY)).child(reaction.count.to_string()))
                        })
                }))
        });

        div()
            .id(SharedString::from(format!("message-{id}")))
            .group(group)
            .role(Role::ListItem)
            .aria_label(if message.starred && !message.revoked {
                format!("{}: {summary}, starred", message.sender.label())
            } else {
                format!("{}: {summary}", message.sender.label())
            })
            .when_some(focus, |el, focus| el.track_focus(&focus))
            .rounded(px(BUBBLE_TIGHT))
            .focus_visible(|style| style.bg(themed_rgb(ACTIVE)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.hovered != Some(id) {
                    this.hovered = Some(id);
                    this.redraw_thread(cx);
                } else if !*hovered && this.hovered == Some(id) {
                    this.hovered = None;
                    this.redraw_thread(cx);
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .when(out, |el| el.items_end())
            .when(!out, |el| el.items_start())
            .max_w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .max_w_full()
                    .children(line),
            )
            .children(reactions)
            .when(picker_open, |el| el.child(self.reaction_picker(id, cx)))
            .when(self.pin_menu == Some(id), |el| el.child(self.pin_choices(id, cx)))
    }

    fn render_links(
        &self,
        id: MessageId,
        links: Vec<Range<usize>>,
        urls: Vec<SharedString>,
        chosen: Option<usize>,
        styled: StyledText,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = urls.len();
        let selected = chosen.unwrap_or(0).min(count - 1);
        let label = if count > 1 {
            format!(
                "Open {}, link {} of {count}. Left and right choose another link.",
                urls[selected],
                selected + 1
            )
        } else {
            format!("Open {}", urls[selected])
        };
        let store = self.store.clone();
        let clicked = urls.clone();
        let text = InteractiveText::new(SharedString::from(format!("text-{id}")), styled).on_click(
            links,
            move |ix, _, cx| {
                if let Some(url) = clicked.get(ix).cloned() {
                    store.update(cx, |store, cx| store.open_outside(url, cx));
                }
            },
        );
        pressable(div().id(SharedString::from(format!("links-{id}"))), Role::Link, label)
            .rounded(px(4.))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.is_keyboard() {
                    let url = urls[selected].clone();
                    this.store.update(cx, |store, cx| store.open_outside(url, cx));
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let step = match event.keystroke.key.as_str() {
                    "right" => 1,
                    "left" => count - 1,
                    _ => return,
                };
                this.link_choice = Some((id, (selected + step) % count));
                cx.stop_propagation();
                cx.notify();
            }))
            .child(text)
    }

    fn hover_actions(
        &self,
        message: &Message,
        set: ActionSet,
        group: SharedString,
        pinned: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = message.id;
        let ActionSet { sent, mine, copyable, forwardable, editable, sticker } = set;
        let favorite = sticker
            && message
                .attachment
                .as_ref()
                .and_then(|attachment| attachment.path.as_ref())
                .is_some_and(|path| self.store.read(cx).is_favorite_sticker(path));
        let copied = self.copied == Some(id);
        let confirming = self.confirm_delete == Some(id);
        let starred = message.starred;
        let on_top = message.wire_id.as_ref().is_some_and(|wire| self.store.read(cx).is_pinned(wire));
        let button = |name: &'static str, glyph: &'static str| {
            let label = match name {
                "reply" => "Reply",
                "react" => "React",
                "copy" if copied => "Copied",
                "copy" => "Copy text",
                "forward" => "Forward",
                "info" => "Message info",
                "resend" => "Send this sticker again",
                "keep" if favorite => "Remove from favourite stickers",
                "keep" => "Add to favourite stickers",
                "edit" => "Edit message",
                "star" if starred => "Remove star",
                "star" => "Star message",
                "pin" if on_top => "Unpin message",
                "pin" => "Pin message",
                _ => "Delete message",
            };
            pressable(div().id(SharedString::from(format!("{name}-{id}"))), Role::Button, label)
                .focus_visible(|style| style.opacity(1.).bg(themed_rgb(FOCUS)))
                .size(px(ACTION_SIZE))
                .flex_none()
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
                .child(icon(glyph, 16., SECONDARY))
        };
        div()
            .flex()
            .flex_none()
            .gap(px(ACTION_GAP))
            .when(!pinned && !confirming && !copied && self.focused_message != Some(id), |el| el.opacity(0.))
            .group_hover(group, |style| style.opacity(1.))
            .when(sent, |el| {
                el.child(button("reply", "reply").on_click(cx.listener(move |this, _, window, cx| {
                    this.start_reply(id, window, cx)
                })))
                .child(button("react", "emoji").on_click(cx.listener(move |this, _, _, cx| {
                    this.react_menu = if this.react_menu == Some(id) { None } else { Some(id) };
                    cx.notify();
                })))
            })
            .when(copyable, |el| {
                let text = message.text.clone();
                el.child(button("copy", if copied { "one" } else { "copy" }).on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_text(id, text.clone(), cx)
                })))
            })
            .when(forwardable, |el| {
                el.child(button("forward", "forward").on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ForwardMessage(id));
                })))
            })
            .when(sticker, |el| {
                el.child(button("resend", "send").on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |store, cx| store.resend_sticker(id, cx));
                    this.show_newest(cx);
                })))
                .child(button("keep", if favorite { "heart-filled" } else { "heart" }).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.toggle_message_sticker(id, cx))
                    },
                )))
            })
            .when(mine, |el| {
                el.child(button("info", "info").on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(OpenMessageInfo(id));
                })))
            })
            .when(sent, |el| {
                el.child(button("star", if starred { "star-filled" } else { "star" }).on_click(cx.listener(
                    move |this, _, _, cx| this.store.update(cx, |store, cx| store.toggle_star(id, cx)),
                )))
                .child(button("pin", if on_top { "unpin" } else { "pin" }).on_click(cx.listener(
                    move |this, _, window, cx| this.change_pin(id, on_top, window, cx),
                )))
            })
            .when(editable, |el| {
                el.child(button("edit", "edit").on_click(cx.listener(move |this, _, window, cx| {
                    this.start_edit(id, window, cx)
                })))
            })
            .when(sent, |el| {
                if !confirming {
                    return el.child(button("delete", "trash").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.confirm_delete = Some(id);
                            cx.notify();
                        },
                    )));
                }
                el.child(
                    confirm_button(format!("delete-for-me-{id}"), "Delete for me").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.confirm_delete = None;
                            this.store
                                .update(cx, |store, cx| store.delete_for_me(id, cx));
                        }),
                    ),
                )
                .when(mine, |el| {
                    el.child(
                        confirm_button(format!("confirm-delete-{id}"), "Delete for everyone")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_delete = None;
                                this.store.update(cx, |store, cx| store.delete(id, cx));
                            })),
                    )
                })
            })
    }

    fn follow_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let focused = window.focused(cx).and_then(|focused| {
            self.message_focus
                .iter()
                .find(|(_, handle)| **handle == focused)
                .map(|(id, _)| *id)
                .or_else(|| {
                    self.focused_message.filter(|id| {
                        self.message_focus.get(id).is_some_and(|handle| handle.contains_focused(window, cx))
                    })
                })
        });
        if focused != self.focused_message {
            self.focused_message = focused;
            self.redraw_thread(cx);
        }
    }

    fn redraw_thread(&self, cx: &mut Context<Self>) {
        self.pane.update(cx, |_, cx| cx.notify());
    }

    fn copy_text(&mut self, id: MessageId, text: SharedString, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        self.copied = Some(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                if this.copied == Some(id) {
                    this.copied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn start_reply(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let found = self
            .store
            .read(cx)
            .current()
            .and_then(|chat| chat.messages.iter().find(|m| m.id == id))
            .map(|m| {
                let text = if m.text.is_empty() {
                    m.media.summary().unwrap_or_default()
                } else {
                    m.text.clone()
                };
                (m.sender.label(), text)
            });
        if let Some((label, text)) = found {
            self.compose = Some(Compose::Reply { id, label, text });
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    fn start_edit(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .store
            .read(cx)
            .current()
            .and_then(|chat| chat.messages.iter().find(|m| m.id == id))
            .map(|m| m.text.clone());
        if let Some(text) = text {
            self.compose = Some(Compose::Edit { id });
            self.set_draft(Draft::literal(&text), window, cx);
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub fn cancel_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mode) = self.compose.take() else {
            return false;
        };
        if matches!(mode, Compose::Edit { .. }) {
            self.set_draft(Draft::default(), window, cx);
            self.keep_draft(cx);
        }
        cx.notify();
        true
    }

    fn render_compose_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, body): (SharedString, SharedString) = match self.compose.as_ref()? {
            Compose::Reply { label, text, .. } => (format!("Replying to {label}").into(), text.clone()),
            Compose::Edit { .. } => ("Editing message".into(), "Press Enter to save, Escape to cancel.".into()),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mb(px(6.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(themed_rgb(BAND))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(div().text_size(text_px(12.5)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().truncate().text_size(text_px(12.5)).text_color(themed_rgb(SECONDARY)).child(body)),
                )
                .child(icon_button("compose-cancel", "close", 15., false).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.cancel_compose(window, cx);
                    },
                )))
                .into_any_element(),
        )
    }

    fn render_pending(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = self.pending_files();
        if files.is_empty() {
            return None;
        }
        Some(
            div()
                .id("pending-files")
                .role(Role::List)
                .aria_label("Files to send")
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .mb(px(6.))
                .max_h(px(168.))
                .overflow_y_scroll()
                .children(files.iter().enumerate().map(|(ix, file)| {
                    let preview = match &file.thumb {
                        Some(thumb) => img(thumb.clone()).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                        None => icon("doc", 18., SECONDARY).into_any_element(),
                    };
                    div()
                        .id(("pending-file", ix))
                        .role(Role::ListItem)
                        .aria_label(format!("{}, {}", file.name, file.size))
                        .w(px(230.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .p(px(6.))
                        .rounded(px(8.))
                        .bg(themed_rgb(BAND))
                        .child(
                            div()
                                .size(px(40.))
                                .flex_none()
                                .rounded(px(6.))
                                .overflow_hidden()
                                .bg(themed_rgb(FILE_ICON))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(preview),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(div().truncate().text_size(text_px(12.5)).child(file.name.clone()))
                                .child(
                                    div()
                                        .text_size(text_px(11.5))
                                        .text_color(themed_rgb(tertiary()))
                                        .child(file.size.clone()),
                                ),
                        )
                        .child(
                            icon_button(("pending-remove", ix), "close", 14., false)
                                .aria_label(format!("Remove {}", file.name))
                                .on_click(cx.listener(move |this, _, window, cx| this.remove_file(ix, window, cx))),
                        )
                }))
                .into_any_element(),
        )
    }

    fn gallery(&self, cx: &App) -> Vec<MessageId> {
        self.store
            .read(cx)
            .current()
            .map(|chat| {
                chat.messages
                    .iter()
                    .filter(|m| {
                        !m.revoked
                            && m.attachment.is_some()
                            && matches!(m.media, Media::Photo | Media::Video { .. })
                    })
                    .map(|m| m.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn emoji_open(&self) -> bool {
        self.picker.is_some()
    }

    pub fn lightbox_open(&self) -> bool {
        self.lightbox.is_some()
    }

    pub fn open_lightbox(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        self.lightbox = Some(id);
        self.saved = None;
        self.store
            .update(cx, |store, cx| store.download(id, AfterDownload::Show, cx));
        self.follow_video(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn close_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            self.video = None;
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub fn seeking_video(&self, window: &Window, cx: &App) -> bool {
        self.video
            .as_ref()
            .is_some_and(|(_, player)| player.read(cx).slider_focused(window))
    }

    fn follow_video(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let message = self
            .lightbox
            .and_then(|id| store.current()?.messages.iter().find(|m| m.id == id));
        let wanted = match message.map(|m| (m.id, &m.media, m.attachment.as_ref().and_then(|a| a.path.clone()))) {
            Some((id, Media::Video { seconds, gif }, Some(path))) => Some((id, path, *seconds, *gif)),
            _ => None,
        };
        let Some((id, path, seconds, gif)) = wanted else {
            if self.video.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self.video.as_ref().is_some_and(|(shown, _)| *shown == id) {
            return;
        }
        self.stop_playback(cx);
        let player = cx.new(|cx| VideoPlayer::new(path, gif, seconds, cx));
        self.video = Some((id, player));
        cx.notify();
    }

    pub fn step_lightbox(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.lightbox else {
            return;
        };
        let gallery = self.gallery(cx);
        let Some(at) = gallery.iter().position(|&id| id == current) else {
            return;
        };
        let next = at as isize + step;
        if next >= 0 && (next as usize) < gallery.len() {
            self.open_lightbox(gallery[next as usize], window, cx);
        }
    }

    fn save_to_downloads(&mut self, path: SharedString, cx: &mut Context<Self>) {
        let shown = self.lightbox;
        cx.spawn(async move |this, cx| {
            let saved = cx.background_executor().spawn(async move { copy_to_downloads(&path) }).await;
            this.update(cx, |this, cx| {
                if let Ok(destination) = saved {
                    this.saved = shown.map(|id| (id, format!("Saved to {}", destination.display()).into()));
                    cx.notify();
                } else {
                    this.store.update(cx, |store, cx| {
                        store.report_error("Could not save this media to Downloads", cx)
                    });
                }
            })
            .ok();
        })
        .detach();
    }

    fn render_lightbox(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.lightbox?;
        let chat = self.store.read(cx).current()?;
        let message = chat.messages.iter().find(|m| m.id == id)?.clone();
        let gallery = self.gallery(cx);
        let at = gallery.iter().position(|&m| m == id).unwrap_or(0);
        let attachment = message.attachment.clone();
        let path = attachment.as_ref().and_then(|a| a.path.clone());
        let thumb = attachment.as_ref().and_then(|a| a.thumb.clone());
        let loading = attachment.as_ref().is_some_and(|a| a.transfer == Transfer::Loading);
        let failed = attachment.as_ref().is_some_and(|a| a.transfer == Transfer::Failed);
        let video = matches!(message.media, Media::Video { .. });
        let chat_name = chat.name.clone();
        let photo = path
            .as_ref()
            .filter(|_| !video)
            .and_then(|path| picture(path, Fit::Full, window, cx));
        let frame = gpui_kit::component::window_paddings(window);
        let viewport = window.viewport_size() - size(frame.left + frame.right, frame.top + frame.bottom);
        let natural = attachment
            .as_ref()
            .filter(|a| a.width > 0 && a.height > 0)
            .map(|a| (a.width as f32, a.height as f32))
            .or_else(|| {
                photo.as_ref().map(|photo| {
                    let size = photo.size(0);
                    (size.width.0 as f32, size.height.0 as f32)
                })
            })
            .unwrap_or((4., 3.));
        let room_w = (f32::from(viewport.width) / zoom() - 168.).max(100.);
        let room_h = (f32::from(viewport.height) / zoom() - 60. - 16. - if message.text.is_empty() { 0. } else { 64. }).max(100.);
        let scale = (room_w / natural.0).min(room_h / natural.1);
        let (fit_w, fit_h) = (natural.0 * scale, natural.1 * scale);
        let subtitle = format!(
            "{} · {}",
            message.sender.label(),
            message.sent_at.format("%-d %B %Y, %H:%M")
        );
        let decoding = path.is_some() && !video && photo.is_none();
        let shown: AnyElement = match (photo, thumb) {
            (Some(photo), _) => img(photo).w(px(fit_w)).h(px(fit_h)).into_any_element(),
            (None, Some(thumb)) => img(thumb)
                .w(px(fit_w))
                .h(px(fit_h))
                .opacity(if video || decoding { 1. } else { 0.6 })
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let note: Option<&str> = match (video, failed) {
            (true, true) => Some("This video could not be downloaded"),
            (false, true) => Some("This photo could not be downloaded"),
            (true, false) if path.is_none() => Some("Loading the video…"),
            (false, false) if loading || path.is_none() => Some("Loading the full photo…"),
            _ => None,
        };
        let player = self
            .video
            .as_ref()
            .filter(|(shown, _)| *shown == id)
            .map(|(_, player)| player.clone());
        let bar_button = |name: &'static str, label: SharedString| {
            pressable(div().id(name), Role::Button, label.clone())
                .focus_visible(|style| style.bg(rgba(0xffffff3d)))
                .h(px(32.))
                .px(px(12.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff1f)))
                .child(label)
        };
        let arrow = |name: &'static str, glyph: &'static str| {
            let label = if glyph == "‹" { "Previous photo" } else { "Next photo" };
            pressable(div().id(name), Role::Button, label)
                .focus_visible(|style| style.bg(rgba(0xffffff3d)))
                .absolute()
                .top(relative(0.5))
                .mt(px(-22.))
                .size(px(44.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0xffffff14))
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff2e)))
                .child(div().text_size(text_px(20.)).child(glyph))
        };
        let open_path_target = path.clone();
        let save_path = path.clone();
        let saved = self.saved.as_ref().filter(|(owner, _)| *owner == id).map(|(_, text)| text.clone());
        let saved_label = if saved.is_some() { "Saved to Downloads" } else { "Save" };
        let element = div()
            .id("lightbox")
            .occlude()
            .w(viewport.width)
            .h(viewport.height)
            .bg(rgba(0x000000fa))
            .text_color(rgb(LIGHTBOX_INK))
            .flex()
            .flex_col()
            .on_click(cx.listener(|this, _, window, cx| this.close_lightbox(window, cx)))
            .child(
                div()
                    .flex_none()
                    .h(px(60.))
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(chat_name))
                            .child(div().truncate().text_size(text_px(12.5)).text_color(rgb(LIGHTBOX_QUIET)).child(subtitle)),
                    )
                    .child(
                        div()
                            .text_size(text_px(12.5))
                            .text_color(rgb(LIGHTBOX_QUIET))
                            .mr(px(8.))
                            .child(format!("{} of {}", at + 1, gallery.len())),
                    )
                    .when_some(open_path_target, |el, target| {
                        el.child(
                            bar_button("lightbox-open", if video { "Play in your video player".into() } else { "Open".into() })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.store.update(cx, |store, cx| store.open_outside(target.clone(), cx));
                                })),
                        )
                    })
                    .when(video && path.is_none(), |el| {
                        el.child(
                            bar_button("lightbox-fetch", "Download and play".into()).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.store.update(cx, |store, cx| store.download(id, AfterDownload::Show, cx));
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when_some(save_path, |el, target| {
                        el.child(bar_button("lightbox-save", saved_label.into()).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.save_to_downloads(target.clone(), cx);
                            },
                        )))
                    })
                    .child(
                        bar_button("lightbox-close", "Close".into()).on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_lightbox(window, cx);
                        })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .px(px(84.))
                    .pb(px(16.))
                    .child(
                        div().size_full().flex().items_center().justify_center().child(
                        div()
                            .id("lightbox-picture")
                            .w(px(fit_w))
                            .h(px(fit_h))
                            .relative()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(shown)
                            .when_some(player, |el, player| el.child(div().absolute().inset_0().child(player)))
                            .when_some(note, |el, note| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(px(16.))
                                        .left_0()
                                        .right_0()
                                        .flex()
                                        .justify_center()
                                        .child(
                                            div()
                                                .px(px(12.))
                                                .py(px(6.))
                                                .rounded(px(8.))
                                                .bg(rgba(0x000000cc))
                                                .text_size(text_px(12.5))
                                                .child(note),
                                        ),
                                )
                            }),
                        ),
                    )
                    .when(at > 0, |el| {
                        el.child(arrow("lightbox-prev", "‹").left(px(20.)).on_click(cx.listener(
                            |this, _, window, cx| {
                                cx.stop_propagation();
                                this.step_lightbox(-1, window, cx);
                            },
                        )))
                    })
                    .when(at + 1 < gallery.len(), |el| {
                        el.child(arrow("lightbox-next", "›").right(px(20.)).on_click(cx.listener(
                            |this, _, window, cx| {
                                cx.stop_propagation();
                                this.step_lightbox(1, window, cx);
                            },
                        )))
                    })
                    .when_some(saved, |el, saved| {
                        el.child(
                            div().absolute().top_0().left_0().right_0().px(px(16.)).flex().justify_center().child(
                                div()
                                    .max_w_full()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(rgba(0x000000cc))
                                    .text_size(text_px(12.5))
                                    .child(saved),
                            ),
                        )
                    }),
            )
            .when(!message.text.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .flex()
                        .justify_center()
                        .px(px(84.))
                        .pb(px(24.))
                        .child(
                            div()
                                .max_w(px(720.))
                                .text_size(text_px(14.))
                                .line_height(text_px(20.))
                                .child(message.text.clone()),
                        ),
                )
            });
        Some(
            deferred(
                anchored()
                    .position(point(frame.left, frame.top))
                    .position_mode(AnchoredPositionMode::Window)
                    .child(element),
            )
            .with_priority(5)
            .into_any_element(),
        )
    }

    fn reaction_picker(&self, id: MessageId, cx: &mut Context<Self>) -> impl IntoElement {
        deferred(
            div()
                .id(SharedString::from(format!("picker-{id}")))
                .absolute()
                .bottom(px(28.))
                .right(px(0.))
                .occlude()
                .flex()
                .gap(px(2.))
                .p(px(4.))
                .rounded(px(10.))
                .bg(themed_rgb(MENU))
                .border_1()
                .border_color(themed_rgb(MENU_LINE))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.react_menu = None;
                    cx.notify();
                }))
                .children(QUICK_REACTIONS.iter().map(|&emoji| {
                    pressable(
                        div().id(SharedString::from(format!("pick-{id}-{emoji}"))),
                        Role::Button,
                        format!("React with {emoji}"),
                    )
                        .size(px(32.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(text_px(18.))
                        .cursor_pointer()
                        .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.react_menu = None;
                            this.store.update(cx, |store, cx| store.react(id, emoji, cx));
                        }))
                        .font_family(EMOJI_FONT)
                        .child(emoji)
                }))
                .when(self.recorder.is_none(), |el| {
                    el.child(
                        pressable(div().id(SharedString::from(format!("pick-more-{id}"))), Role::Button, "More emoji")
                            .size(px(32.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                            .on_click(cx.listener(move |this, _, window, cx| this.react_with_any(id, window, cx)))
                            .child(icon("plus", 18., SECONDARY)),
                    )
                }),
        )
        .with_priority(2)
    }

    fn render_media(&self, message: &Message, nest: u32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = message.id;
        let attachment = message.attachment.clone();
        let transfer = attachment.as_ref().map(|a| a.transfer).unwrap_or(Transfer::Idle);
        let status: SharedString = match transfer {
            Transfer::Loading => "Downloading…".into(),
            Transfer::Failed => "Download failed, click to retry".into(),
            Transfer::Idle => SharedString::default(),
        };
        match &message.media {
            Media::None | Media::Unsupported | Media::Notice(_) => div().into_any_element(),
            Media::Photo | Media::Sticker | Media::Video { .. } => {
                let sticker = matches!(message.media, Media::Sticker);
                let video = match message.media {
                    Media::Video { seconds, .. } => Some(seconds),
                    _ => None,
                };
                let (w, h) = photo_size(attachment.as_ref(), sticker);
                let path = attachment.as_ref().and_then(|a| a.path.clone());
                let thumb = attachment.as_ref().and_then(|a| a.thumb.clone());
                let loaded = path
                    .as_ref()
                    .filter(|_| video.is_none())
                    .and_then(|path| picture(path, Fit::Bubble, window, cx));
                let shown: AnyElement = match (loaded, thumb) {
                    (Some(photo), _) => img(photo)
                        .size_full()
                        .object_fit(if sticker { ObjectFit::Contain } else { ObjectFit::Cover })
                        .into_any_element(),
                    (None, Some(thumb)) => img(thumb).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                    (None, None) if path.is_some() => div().into_any_element(),
                    (None, None) => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("photo", 28., tertiary()))
                        .into_any_element(),
                };
                let clickable = attachment.is_some();
                let is_video = video.is_some();
                div()
                    .id(SharedString::from(format!("media-{id}")))
                    .relative()
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .when(!sticker, |el| el.bg(themed_rgb(nest)))
                    .when(clickable && !sticker, |el| {
                        pressable(el, Role::Button, if is_video { "Open video" } else { "Open photo" })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_lightbox(id, window, cx);
                        }))
                    })
                    .child(shown)
                    .when_some(video, |el, seconds| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .size(px(44.))
                                        .rounded_full()
                                        .bg(rgba(0x000000aa))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon("play", 20., STRONG)),
                                ),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom(px(6.))
                                .right(px(8.))
                                .text_size(text_px(11.5))
                                .text_color(themed_rgb(STRONG))
                                .child(duration(seconds)),
                        )
                    })
                    .when(!status.is_empty(), |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(6.))
                                .left(px(8.))
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(rgba(0x000000aa))
                                .text_size(text_px(11.5))
                                .text_color(themed_rgb(STRONG))
                                .child(status.clone()),
                        )
                    })
                    .into_any_element()
            }
            Media::Voice(note) => self.voice_note(id, note, nest, status, cx).into_any_element(),
            Media::File(file) => {
                let meta = if status.is_empty() { file.meta.clone() } else { status };
                div()
                    .id(SharedString::from(format!("file-{id}")))
                    .when(attachment.is_some(), |el| {
                        pressable(el, Role::Button, format!("Open {}", file.name)).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            this.store
                                .update(cx, |store, cx| store.download(id, AfterDownload::Open, cx));
                            cx.notify();
                        }))
                    })
                    .child(media_card("doc", file.name.clone(), meta, nest))
                    .into_any_element()
            }
            Media::Location { lat, lng } => {
                let meta = format!("{lat:.5}, {lng:.5}").into();
                self.place_card(id, (*lat, *lng), "Location", meta, nest, cx)
            }
            Media::LiveLocation(live) => {
                let meta = live.status(message.sent_at, crate::model::now()).into();
                self.place_card(id, (live.lat, live.lng), "Live location", meta, nest, cx)
            }
            Media::Contact { name, number } => {
                let person = SharedContact {
                    name: name.clone(),
                    number: number.clone(),
                };
                self.contact_card(id, 0, &person, nest, cx)
            }
            Media::Contacts(people) => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(people.iter().enumerate().map(|(ix, person)| self.contact_card(id, ix, person, nest, cx)))
                .into_any_element(),
            Media::Poll(poll) => self.render_poll(id, poll, nest, cx).into_any_element(),
            Media::ViewOnce(label) => {
                media_card("photo", label.clone(), "Open it on your phone to see it".into(), nest).into_any_element()
            }
        }
    }

    fn place_card(
        &self,
        id: MessageId,
        (lat, lng): (f64, f64),
        title: &'static str,
        meta: SharedString,
        nest: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let url: SharedString = format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lng}#map=16/{lat}/{lng}").into();
        pressable(
            div().id(SharedString::from(format!("place-{id}"))),
            Role::Link,
            format!("Open {} on the map", title.to_lowercase()),
        )
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |store, cx| store.open_outside(url.clone(), cx));
            }))
            .child(media_card("place", title.into(), meta, nest))
            .into_any_element()
    }

    fn contact_card(
        &self,
        id: MessageId,
        ix: usize,
        person: &SharedContact,
        nest: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let SharedContact { name, number } = person.clone();
        let meta: SharedString = if number.is_empty() {
            "Contact card".into()
        } else {
            format!("{number} · click to copy").into()
        };
        let jid = contact_jid(&number);
        let saved = jid.as_deref().is_some_and(|jid| self.store.read(cx).is_saved_contact(jid));
        let copy = number.clone();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(themed_rgb(nest))
            .child(
                div()
                    .id(SharedString::from(format!("contact-{id}-{ix}")))
                    .flex_1()
                    .when(!number.is_empty(), |el| {
                        pressable(el, Role::Button, format!("Copy the number of {name}"))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                            })
                    })
                    .child(media_card("dot", name.clone(), meta, nest)),
            )
            .when_some(jid, |el, jid| {
                let chat = jid.clone();
                let shown = name.clone();
                let action = if saved {
                    div()
                        .flex()
                        .justify_center()
                        .text_size(text_px(12.5))
                        .text_color(themed_rgb(tertiary()))
                        .child("Saved")
                        .into_any_element()
                } else {
                    let shown = name.clone();
                    text_button(SharedString::from(format!("contact-save-{id}-{ix}")), "Save", false)
                        .aria_label(format!("Save {name} to your contacts"))
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.save_contact(jid.clone(), shown.to_string(), cx));
                        }))
                        .into_any_element()
                };
                el.child(
                    text_button(SharedString::from(format!("contact-message-{id}-{ix}")), "Message", false)
                        .aria_label(format!("Message {name}"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(MessageContact {
                                jid: chat.clone(),
                                name: shown.to_string(),
                            });
                        })),
                )
                .child(div().min_w(px(60.)).mr(px(8.)).flex().justify_center().child(action))
            })
            .into_any_element()
    }

    fn render_poll(&self, id: MessageId, poll: &PollInfo, nest: u32, cx: &mut Context<Self>) -> impl IntoElement {
        let total: u32 = poll.options.iter().map(|o| o.votes).sum::<u32>().max(1);
        div()
            .w(px(360.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(themed_rgb(nest))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(text_px(14.)).child(poll.question.clone()))
            .child(
                div()
                    .text_size(text_px(11.5))
                    .text_color(themed_rgb(tertiary()))
                    .child(if poll.multiple { "Select one or more" } else { "Select one" }),
            )
            .children(poll.options.iter().enumerate().map(|(ix, option)| {
                let share = option.votes as f32 / total as f32;
                pressable(
                    div().id(SharedString::from(format!("poll-{id}-{ix}"))),
                    if poll.multiple { Role::CheckBox } else { Role::RadioButton },
                    format!("{}, {} votes", option.name, option.votes),
                )
                    .aria_toggled(if option.mine { Toggled::True } else { Toggled::False })
                    .relative()
                    .h(px(34.))
                    .rounded(px(7.))
                    .overflow_hidden()
                    .bg(themed_rgb(FILE_ICON))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.vote(id, ix, cx));
                    }))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .bottom_0()
                            .w(relative(share))
                            .bg(themed_rgb(if option.mine { 0x4a4a4a } else { 0x363636 })),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(themed_rgb(if option.mine { STRONG } else { tertiary() }))
                                    .when(option.mine, |el| el.bg(themed_rgb(STRONG))),
                            )
                            .child(div().flex_1().truncate().child(option.name.clone()))
                            .child(
                                div()
                                    .text_size(text_px(12.))
                                    .text_color(themed_rgb(SECONDARY))
                                    .child(option.votes.to_string()),
                            ),
                    )
            }))
    }

    fn voice_note(
        &self,
        id: MessageId,
        note: &VoiceNote,
        nest: u32,
        status: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let playing = self.playing.as_ref().filter(|p| p.id == id);
        let running = playing.is_some_and(Playing::running);
        let seconds = note.seconds;
        let total = seconds.max(1) as f32;
        let at = playing.map_or(0., |p| p.position(self.voice_speed)).min(total);
        let bars = waveform(&note.waveform);
        let lit = ((at / total).min(1.) * bars.len() as f32) as usize;
        let label: SharedString = if !status.is_empty() {
            status
        } else if playing.is_some() {
            duration(at as u32).into()
        } else {
            duration(seconds).into()
        };
        let speed = speed_label(self.voice_speed);
        let next = speed_label(next_speed(self.voice_speed));
        let wave_bounds = Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
        let measured = wave_bounds.clone();
        let entity = cx.entity().downgrade();
        let entity_back = entity.clone();
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(6.))
            .pr(px(10.))
            .py(px(6.))
            .rounded(px(22.))
            .bg(themed_rgb(nest))
            .child(
                pressable(
                    div().id(SharedString::from(format!("play-{id}"))),
                    Role::Button,
                    if running {
                        "Pause voice note"
                    } else if playing.is_some() {
                        "Continue voice note"
                    } else {
                        "Play voice note"
                    },
                )
                    .size(px(32.))
                    .flex_none()
                    .rounded_full()
                    .bg(themed_rgb(ACCENT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                    .focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_playback(id, cx)))
                    .child(icon(if running { "pause" } else { "play" }, 15., ON_ACCENT)),
            )
            .child(
                pressable(
                    div().id(SharedString::from(format!("wave-{id}"))),
                    Role::Slider,
                    "Voice note position",
                )
                    .aria_value(format!("{} of {}", duration(at as u32), duration(seconds)))
                    .aria_numeric_value(at as f64)
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(seconds as f64)
                    .aria_numeric_value_step(SKIP_SECONDS as f64)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .h(px(28.))
                    .px(px(2.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        let x = match event {
                            ClickEvent::Mouse(event) => event.up.position.x,
                            ClickEvent::Touch(event) => event.position.x,
                            ClickEvent::Keyboard(_) => return,
                        };
                        let bounds = measured.get();
                        let width = f32::from(bounds.size.width);
                        if width <= 0. {
                            return;
                        }
                        let fraction = (f32::from(x - bounds.left()) / width).clamp(0., 1.);
                        this.seek_voice(id, fraction * seconds as f32, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        let by = match event.keystroke.key.as_str() {
                            "left" => -SKIP_SECONDS,
                            "right" => SKIP_SECONDS,
                            _ => return,
                        };
                        cx.stop_propagation();
                        this.skip_voice(id, by, seconds as f32, cx);
                    }))
                    .on_a11y_action(AccessibleAction::Increment, move |_, _, cx| {
                        entity
                            .update(cx, |this, cx| this.skip_voice(id, SKIP_SECONDS, seconds as f32, cx))
                            .ok();
                    })
                    .on_a11y_action(AccessibleAction::Decrement, move |_, _, cx| {
                        entity_back
                            .update(cx, |this, cx| this.skip_voice(id, -SKIP_SECONDS, seconds as f32, cx))
                            .ok();
                    })
                    .child(
                        canvas(move |bounds, _, _| wave_bounds.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    )
                    .children(bars.into_iter().enumerate().map(|(ix, height)| {
                        div()
                            .w(px(3.))
                            .h(px(height))
                            .rounded(px(2.))
                            .bg(themed_rgb(if ix < lit { STRONG } else { WAVE }))
                    })),
            )
            .child(
                div()
                    .min_w(px(28.))
                    .text_size(text_px(12.))
                    .text_color(themed_rgb(SECONDARY))
                    .child(label),
            )
            .child(
                pressable(
                    div().id(SharedString::from(format!("speed-{id}"))),
                    Role::Button,
                    format!("Playback speed {speed}, change to {next}"),
                )
                    .flex_none()
                    .min_w(px(36.))
                    .h(px(22.))
                    .px(px(6.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(text_px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(themed_rgb(SECONDARY))
                    .hover(|style| style.bg(themed_rgb(ICON_HOVER)).text_color(themed_rgb(STRONG)))
                    .on_click(cx.listener(|this, _, _, cx| this.change_voice_speed(cx)))
                    .child(speed),
            )
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let timer = store
            .current()
            .map(|chat| chat.timer)
            .filter(|timer| *timer > 0)
            .map(|timer| format!("Messages disappear after {}", crate::model::timer_label(timer)));
        let (title, status, live) = match store.current() {
            Some(chat) => {
                let live = chat.typing || chat.presence.as_deref() == Some("online");
                let status = if chat.typing {
                    "typing…".into()
                } else {
                    chat.presence.clone().unwrap_or_else(|| chat.status.clone())
                };
                (chat.name.clone(), status, live)
            }
            None => (SharedString::default(), SharedString::default(), false),
        };
        let callable = store.call().is_none() && store.current().is_some_and(|chat| !chat.group);
        let current = store.current().map(Chat::without_messages);
        let header_avatar = current.map(|chat| chat_picture(&chat, 38., window, cx));
        div()
            .flex_none()
            .border_b_1()
            .border_color(themed_rgb(LINE))
            .child(
                column()
                    .relative()
                    .h(px(64.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when_some(header_avatar, |el, picture| el.child(picture))
                    .child(
                        pressable(div().id("chat-info"), Role::Button, format!("Open info about {title}"))
                            .aria_description(status.clone())
                            .flex_1()
                            .min_w(px(0.))
                            .mx(px(-8.))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|style| style.bg(themed_rgb(HOVER)))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenInfo)))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text_px(16.))
                                    .line_height(text_px(22.))
                                    .font_weight(FontWeight(650.))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(text_px(12.5))
                                    .when_some(timer, |el, timer| {
                                        el.child(
                                            div()
                                                .flex_none()
                                                .text_color(themed_rgb(SECONDARY))
                                                .child(timer),
                                        )
                                        .child(div().flex_none().text_color(themed_rgb(tertiary())).child("·"))
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_color(themed_rgb(if live { PRIMARY } else { tertiary() }))
                                            .child(status),
                                    ),
                            ),
                    )
                    .when(callable, |el| {
                        el.child(icon_button("call", "phone", 18., false).on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.start_call(cx));
                        })))
                    })
                    .child(
                        icon_button("find", "search", 18., self.find_open).on_click(cx.listener(
                            |this, _, window, cx| {
                                if this.find_open {
                                    this.close_find(window, cx);
                                } else {
                                    this.open_find(window, cx);
                                }
                            },
                        )),
                    )
                    .child(
                        icon_button("more", "more", 18., self.menu == Some(Menu::More))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_chat_menu(window, cx))),
                    )
                    .when(self.menu == Some(Menu::More), |el| el.child(self.render_chat_menu(window, cx))),
            )
    }

    fn more_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (pinned, archived) = self
            .store
            .read(cx)
            .current()
            .map(|chat| (chat.pinned, chat.archived))
            .unwrap_or_default();
        let mute = self.mute_item(cx);
        let timer = self.timer_item(cx);
        let person = self.person_items(cx);
        let removal = self.removal_items(cx);
        self.show_panel(
            self.chat_menu_panel(window, cx)
                .child(
                    menu_item("pin", "pin", if pinned { "Unpin chat" } else { "Pin chat" })
                        .track_focus(&self.chat_menu.first)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.store.update(cx, |store, cx| store.toggle_pin(cx));
                            this.finish_chat_menu(window, cx);
                        })),
                )
                .child(mute)
                .child(menu_item("unread", "dot", "Mark as unread").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.store.update(cx, |store, cx| store.mark_unread(cx));
                        this.finish_chat_menu(window, cx);
                    },
                )))
                .child(
                    menu_item("archive", "archive", if archived { "Unarchive chat" } else { "Archive chat" })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.store.update(cx, |store, cx| store.toggle_archive(cx));
                            this.finish_chat_menu(window, cx);
                        })),
                )
                .child(timer)
                .children(person)
                .children(removal),
        )
    }

    fn render_find(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_query = !self.find.read(cx).value().trim().is_empty();
        let count = if self.matches.is_empty() {
            if has_query { "No matches".to_string() } else { String::new() }
        } else {
            format!("{} of {}", self.match_ix + 1, self.matches.len())
        };
        div().flex_none().border_b_1().border_color(themed_rgb(LINE)).child(
            column()
                .h(px(48.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .h(px(32.))
                        .pl(px(10.))
                        .pr(px(8.))
                        .rounded(px(8.))
                        .bg(themed_rgb(NEST))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("search", 15., SECONDARY))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(Input::new(&self.find).appearance(false).text_size(text_px(13.5))),
                        ),
                )
                .child(
                    div()
                        .min_w(px(72.))
                        .flex()
                        .justify_end()
                        .text_size(text_px(12.))
                        .text_color(themed_rgb(tertiary()))
                        .child(count),
                )
                .child(icon_button("find-close", "close", 16., false).on_click(cx.listener(
                    |this, _, window, cx| this.close_find(window, cx),
                ))),
        )
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((recorder, _)) = &self.recorder {
            return div().flex_none().pb(px(12.)).child(column().child(recorder.clone()));
        }
        let ready = self.ready(cx);
        let field = div()
            .py(px(6.5))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step_name(true, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step_name(false, cx)))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| this.dismiss_names(cx)))
            .capture_action(cx.listener(|this, _: &Paste, window, cx| this.paste_files(window, cx)))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.pick_name(None, window, cx)))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if !action.shift && !action.secondary {
                    this.pick_name(None, window, cx);
                }
            }))
            .child(
                Textarea::new(&self.composer)
                    .appearance(false)
                    .text_size(text_px(14.))
                    .line_height(text_px(21.)),
            );

        let send_label = if ready { "Send message" } else { "Record a voice note" };
        let send_button = pressable(div().id("send"), Role::Button, send_label)
            .size(px(34.))
            .flex_none()
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(ready, |el| {
                el.bg(themed_rgb(ACCENT))
                    .hover(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                    .focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
            })
            .when(!ready, |el| el.hover(|style| style.bg(themed_rgb(ICON_HOVER))))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_menu(cx);
                if this.ready(cx) {
                    this.send(window, cx);
                } else {
                    this.start_recording(window, cx);
                }
            }))
            .child(if ready {
                icon("send", 19., ON_ACCENT)
            } else {
                icon("mic", 19., SECONDARY)
            });

        div().flex_none().pb(px(12.)).child(
            column()
                .relative()
                .children(self.render_blocked(cx))
                .children(self.render_compose_bar(cx))
                .children(self.render_pending(cx))
                .child(self.link_preview.clone())
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_end()
                        .gap(px(12.))
                        .pl(px(16.))
                        .pr(px(8.))
                        .py(px(7.))
                        .rounded(px(10.))
                        .bg(themed_rgb(BAND))
                        .children(self.picker.as_ref().map(|(picker, _)| deferred(picker.clone()).with_priority(1)))
                        .children(
                            self.sticker_picker
                                .as_ref()
                                .map(|(picker, _)| deferred(picker.clone()).with_priority(1)),
                        )
                        .children(self.completion.as_ref().map(|completion| name_list(completion, cx)))
                        .when(self.menu == Some(Menu::Attach), |el| {
                            el.child(deferred(self.attach_menu.clone()).with_priority(1))
                        })
                        .child(
                            icon_button("attach", "plus", 19., self.menu == Some(Menu::Attach))
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_attach(window, cx))),
                        )
                        .child(div().flex_1().min_w(px(0.)).child(field))
                        .child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .child(
                                    icon_button("emoji", "emoji", 19., self.menu == Some(Menu::Emoji) && self.reacting.is_none())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_emoji(window, cx)
                                        })),
                                )
                                .child(
                                    icon_button("stickers", "sticker", 19., self.menu == Some(Menu::Stickers))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_stickers(window, cx)
                                        })),
                                )
                                .child(send_button),
                        ),
                ),
        )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let no_chats = self.store.read(cx).chat_count() == 0;
        let state = if no_chats {
            EmptyState::new("no-chats", "Your chats are on their way")
                .description("WhatsApp is sending your recent chats. They appear on the left as they arrive.")
                .illustration(Illustration::Inbox)
        } else {
            EmptyState::new("no-chat-open", "No chat open")
                .description("Pick a chat on the left, or start a new one.")
                .illustration(Illustration::Comments)
                .action(
                    EmptyStateAction::new("empty-new-chat", "New chat")
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(NewChat), cx)),
                )
                .action(
                    EmptyStateAction::new("empty-search", "Search chats")
                        .secondary()
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(Search), cx)),
                )
        };
        div().size_full().flex().items_center().justify_center().child(
            state
                .size(EmptyStateSize::Lg)
                .colors(empty_colors(SHEET))
                .animated(true),
        )
    }

    fn render_empty_thread(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .store
            .read(cx)
            .current()
            .map(|chat| chat.first_name())
            .unwrap_or_default();
        div().size_full().flex().items_center().justify_center().child(
            EmptyState::new("empty-thread", format!("Say hello to {name}"))
                .description("Messages you send in this chat appear here.")
                .illustration(Illustration::Comments)
                .colors(empty_colors(SHEET))
                .animated(true),
        )
    }
}

impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lightbox = self.render_lightbox(window, cx);
        let has_chat = self.store.read(cx).current().is_some();
        let empty_thread = self
            .store
            .read(cx)
            .current()
            .is_some_and(|chat| chat.loaded && chat.messages.is_empty() && !chat.typing);
        div()
            .track_focus(&self.focus)
            .children(lightbox)
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .pb(px(8.))
            .pr(px(8.))
            .child(
                div()
                    .size_full()
                    .bg(themed_rgb(SHEET))
                    .rounded(px(10.))
                    .flex()
                    .flex_col()
                    .min_h(px(0.))
                    .when(!has_chat, |el| el.child(self.render_empty(cx)))
                    .when(has_chat, |el| {
                        el.drag_over::<ExternalPaths>(|style, _, _, _| style.bg(themed_rgb(ACTIVE)))
                            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                                this.drop_files(dropped, window, cx)
                            }))
                            .child(self.render_header(window, cx))
                            .when(self.find_open, |el| el.child(self.render_find(cx)))
                            .children(self.render_save_contact(cx))
                            .children(self.render_pin(cx))
                            .child(if empty_thread {
                                div().flex_1().min_h(px(0.)).child(self.render_empty_thread(cx)).into_any_element()
                            } else {
                                div()
                                    .flex_1()
                                    .min_h(px(0.))
                                    .child(
                                        self.pane
                                            .clone()
                                            .cached(StyleRefinement::default().size_full()),
                                    )
                                    .into_any_element()
                            })
                            .child(self.render_composer(cx))
                    }),
            )
    }
}

fn placeholder_for(store: &Entity<Store>, cx: &App) -> SharedString {
    store
        .read(cx)
        .current()
        .map(|chat| format!("Message {}", chat.name).into())
        .unwrap_or_default()
}

fn column() -> Div {
    div().w_full().max_w(px(COLUMN)).mx_auto().px(px(24.))
}

fn notice_line(message: &Message) -> Stateful<Div> {
    let line = message.media.summary().unwrap_or_default();
    div()
        .id(SharedString::from(format!("message-{}", message.id)))
        .role(Role::ListItem)
        .aria_label(line.clone())
        .max_w(px(BUBBLE_MAX))
        .px(px(10.))
        .py(px(3.))
        .text_center()
        .text_size(text_px(11.5))
        .line_height(text_px(17.))
        .text_color(themed_rgb(tertiary()))
        .child(line)
}

fn day_separator(date: NaiveDate) -> impl IntoElement {
    let label = match (today() - date).num_days() {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        2..=6 => date.format("%A").to_string(),
        _ => format!("{} {} {}", date.format("%A"), date.day(), date.format("%B %Y")),
    };
    div().flex().justify_center().child(
        div()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(8.))
            .bg(themed_rgb(BUBBLE_IN))
            .text_size(text_px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(themed_rgb(SECONDARY))
            .child(label),
    )
}

#[derive(Clone, Copy)]
struct ActionSet {
    sent: bool,
    mine: bool,
    copyable: bool,
    forwardable: bool,
    editable: bool,
    sticker: bool,
}

impl ActionSet {
    fn of(message: &Message) -> Self {
        let sent = message.wire_id.is_some();
        let mine = sent && message.sender.is_me();
        Self {
            sent,
            mine,
            copyable: !message.text.is_empty(),
            forwardable: message.can_forward(),
            sticker: sent && !message.revoked && matches!(message.media, Media::Sticker),
            editable: mine
                && message.media.icon().is_none()
                && !message.text.is_empty()
                && (crate::model::now() - message.sent_at).num_minutes() < EDIT_WINDOW_MINUTES,
        }
    }

    fn width(self) -> f32 {
        let count = [self.sent, self.sent, self.copyable, self.forwardable, self.mine, self.editable, self.sent]
            .into_iter()
            .chain([self.sent; 2])
            .chain([self.sticker; 2])
            .filter(|shown| *shown)
            .count() as f32;
        count * ACTION_SIZE + (count - 1.).max(0.) * ACTION_GAP
    }
}

struct Position {
    first: bool,
    last: bool,
    out: bool,
    show_name: bool,
}

fn media_card(glyph: &str, name: SharedString, meta: SharedString, nest: u32) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .pl(px(8.))
        .pr(px(16.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(themed_rgb(nest))
        .child(
            div()
                .size(px(36.))
                .rounded(px(7.))
                .bg(themed_rgb(FILE_ICON))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, 18., SECONDARY)),
        )
        .child(
            div()
                .child(div().text_size(text_px(13.)).font_weight(FontWeight::SEMIBOLD).child(name))
                .when(!meta.is_empty(), |el| {
                    el.child(div().text_size(text_px(11.5)).text_color(themed_rgb(tertiary())).child(meta))
                }),
        )
}

fn photo_size(attachment: Option<&Attachment>, sticker: bool) -> (f32, f32) {
    if sticker {
        return (140., 140.);
    }
    let (w, h) = attachment
        .filter(|a| a.width > 0 && a.height > 0)
        .map(|a| (a.width as f32, a.height as f32))
        .unwrap_or((4., 3.));
    let scale = (PHOTO_MAX_W / w).min(PHOTO_MAX_H / h);
    ((w * scale).max(120.), (h * scale).max(90.))
}

fn waveform(sent: &[u8]) -> Vec<f32> {
    let levels: Vec<f32> = sent.iter().map(|bar| (*bar as f32 / 100.).min(1.)).collect();
    bars(&levels, BUBBLE_BARS)
        .into_iter()
        .map(|level| BUBBLE_BAR_LOW + level * BUBBLE_BAR_GROWTH)
        .collect()
}

fn decrypt_voice(path: &str) -> Result<Arc<[u8]>, String> {
    crate::security::data_key()
        .and_then(|key| crate::security::read_media_file(Path::new(path), &key))
        .map(Arc::from)
        .map_err(|_| "Could not read this voice note".to_string())
}

fn end_child(child: Option<Child>) {
    if let Some(mut child) = child {
        child.kill().ok();
        child.wait().ok();
    }
}

fn play(bytes: Arc<[u8]>, from: f32, speed: f32) -> Result<Child, String> {
    let filter = playback_filter(from, speed);
    let mut child = program("ffplay")
        .args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-af", filter.as_str(), "-i", "pipe:0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Voice notes need ffplay, install ffmpeg to hear them".to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    Ok(child)
}

fn copy_to_downloads(path: &str) -> std::io::Result<PathBuf> {
    let source = Path::new(path);
    let dir = crate::folders::downloads_folder();
    std::fs::create_dir_all(&dir)?;
    let key = crate::security::data_key()?;
    let bytes = crate::security::read_media_file(source, &key)?;
    let (mut file, destination) = crate::files::create_unused(&dir, source.file_name().unwrap_or_default())?;
    file.write_all(&bytes).and_then(|()| file.sync_all()).inspect_err(|_| {
        std::fs::remove_file(&destination).ok();
    })?;
    Ok(destination)
}

fn save_recording(samples: &[i16]) -> Result<PathBuf, String> {
    let problem = |error: std::io::Error| error.to_string();
    let file = crate::voice::encode(samples)?;
    let key = crate::security::data_key().map_err(problem)?;
    let path = crate::wa::media_dir().join(format!("voice-{}.ogg", chrono::Local::now().timestamp_millis()));
    crate::security::write_media_file(&path, &file, &key).map_err(problem)?;
    Ok(path)
}

fn confirm_button(id: String, label: &'static str) -> Stateful<Div> {
    pressable(div().id(SharedString::from(id)), Role::Button, label)
        .h(px(26.))
        .px(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .bg(themed_rgb(FOCUS))
        .text_size(text_px(12.))
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
        .child(label)
}

fn menu_panel(cx: &mut Context<Conversation>) -> Stateful<Div> {
    div()
        .id("menu")
        .role(Role::Menu)
        .aria_label("Menu")
        .absolute()
        .occlude()
        .p(px(4.))
        .rounded(px(10.))
        .bg(themed_rgb(MENU))
        .border_1()
        .border_color(themed_rgb(MENU_LINE))
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.close_menu(cx);
        }))
}

fn name_list(completion: &Completion, cx: &mut Context<Conversation>) -> AnyElement {
    let row = |ix: usize, label: SharedString, cx: &mut Context<Conversation>| {
        let selected = ix == completion.selected;
        div()
            .id(("emoji-name", ix))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(selected)
            .h(px(32.))
            .px(px(10.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .when(selected, |el| el.bg(themed_rgb(FOCUS)))
            .when(!selected, |el| el.hover(|style| style.bg(themed_rgb(MENU_HOVER))))
            .on_click(cx.listener(move |this, _, window, cx| this.pick_name(Some(ix), window, cx)))
    };
    let (label, rows): (&str, Vec<AnyElement>) = match &completion.choices {
        Choices::Emoji(matches) => (
            "Emoji names",
            matches
                .iter()
                .enumerate()
                .map(|(ix, emoji)| {
                    row(ix, emoji.label.into(), cx)
                        .child(div().flex_none().font_family(EMOJI_FONT).text_size(text_px(17.)).child(emoji.glyph))
                        .child(div().flex_1().min_w(px(0.)).truncate().child(emoji.label))
                        .child(
                            div()
                                .max_w(px(130.))
                                .truncate()
                                .text_size(text_px(12.))
                                .text_color(themed_rgb(tertiary()))
                                .child(format!(":{}:", emoji.name())),
                        )
                        .into_any_element()
                })
                .collect(),
        ),
        Choices::Members(members) => (
            "Group members",
            members
                .iter()
                .enumerate()
                .map(|(ix, member)| {
                    row(ix, format!("Mention {}", member.name).into(), cx)
                        .child(div().flex_1().min_w(px(0.)).truncate().child(member.name.clone()))
                        .into_any_element()
                })
                .collect(),
        ),
    };
    deferred(
        div()
            .id("emoji-names")
            .role(Role::ListBox)
            .aria_label(label)
            .absolute()
            .bottom(relative(1.))
            .left(px(0.))
            .mb(px(8.))
            .w(px(340.))
            .occlude()
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .p(px(4.))
            .rounded(px(10.))
            .bg(themed_rgb(MENU))
            .border_1()
            .border_color(themed_rgb(MENU_LINE))
            .children(rows),
    )
    .with_priority(1)
    .into_any_element()
}

fn menu_item(id: &'static str, glyph: &'static str, label: &'static str) -> Stateful<Div> {
    pressable(div().id(id), Role::MenuItem, label)
        .w_full()
        .h(px(32.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG)))
        .child(icon(glyph, 17., SECONDARY))
        .child(label)
}

fn text_highlights(
    links: &[Range<usize>],
    matches: &[Range<usize>],
    marks: &[(Range<usize>, Mark)],
    mentions: &[(Range<usize>, bool)],
    chosen: Option<usize>,
    current_match: bool,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let underline = Some(UnderlineStyle {
        thickness: px(1.),
        color: None,
        wavy: false,
    });
    let found = HighlightStyle {
        color: Some(themed_rgb(ON_ACCENT).into()),
        background_color: Some(themed_rgb(if current_match { STRONG } else { 0x8c8c8c }).into()),
        ..Default::default()
    };
    let picked = HighlightStyle {
        color: Some(themed_rgb(ON_ACCENT).into()),
        background_color: Some(themed_rgb(0x8c8c8c).into()),
        underline,
        ..Default::default()
    };
    let mut edges: Vec<usize> = links
        .iter()
        .chain(matches)
        .chain(marks.iter().map(|(range, _)| range))
        .chain(mentions.iter().map(|(range, _)| range))
        .flat_map(|range| [range.start, range.end])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    edges
        .windows(2)
        .filter_map(|pair| {
            let range = pair[0]..pair[1];
            let covers = |outer: &Range<usize>| outer.start <= range.start && range.end <= outer.end;
            let link = links.iter().position(covers);
            let hit = matches.iter().any(covers);
            let mut style = match (link, hit) {
                (None, false) => HighlightStyle::default(),
                (None, true) => found,
                (Some(_), true) => HighlightStyle { underline, ..found },
                (Some(ix), false) if chosen == Some(ix) => picked,
                (Some(_), false) => HighlightStyle {
                    underline,
                    ..Default::default()
                },
            };
            if let Some((_, me)) = mentions.iter().find(|(outer, _)| covers(outer)) {
                style.font_weight = Some(FontWeight::SEMIBOLD);
                if *me && !hit {
                    style.color = Some(themed_rgb(ON_ACCENT).into());
                    style.background_color = Some(themed_rgb(ACCENT).into());
                }
            }
            let mut code = false;
            for (_, mark) in marks.iter().filter(|(outer, _)| covers(outer)) {
                match mark {
                    Mark::Bold => style.font_weight = Some(FontWeight::BOLD),
                    Mark::Italic => style.font_style = Some(FontStyle::Italic),
                    Mark::Strike => {
                        style.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.),
                            color: None,
                        })
                    }
                    Mark::Code => code = true,
                }
            }
            (code || style != HighlightStyle::default()).then_some((range, style))
        })
        .collect()
}

/**
 * @name find_ranges
 * @description Byte ranges of every case-insensitive (ASCII) occurrence of the query in the text.
 *
 * @example
 * assert_eq!(find_ranges("Ik ga, ik kom", "ik"), vec![0..2, 7..9]);
 */
pub fn find_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let needle = query.as_bytes();
    let hay = text.as_bytes();
    if needle.is_empty() || needle.len() > hay.len() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut ix = 0;
    while ix + needle.len() <= hay.len() {
        let end = ix + needle.len();
        if text.is_char_boundary(ix)
            && text.is_char_boundary(end)
            && hay[ix..end].eq_ignore_ascii_case(needle)
        {
            ranges.push(ix..end);
            ix = end;
        } else {
            ix += 1;
        }
    }
    ranges
}

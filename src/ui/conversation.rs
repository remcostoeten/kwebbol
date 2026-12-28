mod playback;
mod attaching;
mod composer;
mod bubbles;
mod lightbox;
use attaching::save_recording;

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

    pub fn show_newest(&self, cx: &mut Context<Self>) {
        self.list.scroll_to_end();
        self.redraw_thread(cx);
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

    pub fn emoji_open(&self) -> bool {
        self.picker.is_some()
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

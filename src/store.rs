use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::{Context, EventEmitter, SharedString, Task};
use rusqlite::Connection;

mod chat_menu;

pub use chat_menu::Report;

use crate::db::{self, NameRank, StoredMessage, StoredSearch};
use crate::call::CallUpdate;
use crate::formatting::plain;
use crate::links::invite_code;
use crate::marked::Pin;
use crate::mentions::wire_text;
use crate::model::{
    Attachment, Call, CallPhase, Chat, ChatId, Delivery, FileInfo, Filter, HistorySync, LinkPreview, Media, Member, Mention,
    Message, MessageId, Quote, Reaction, Sender, StatusPost, Transfer, VoiceNote, WireId, local_time, now,
};
use crate::mute::MuteFor;
use crate::settings::{self, Settings};
use crate::tray::{CallState, ConnectionState, MAX_UNREAD_ITEMS, NotificationSnooze, Snapshot, UnreadChat};
use crate::wa::{self, Bridge, Command, Inbound, QuoteTarget};

mod info;
pub use info::InviteStep;
mod marked;
mod profile;
mod receipts;
mod removal;
mod stickers;

const NOTIFY_WITHIN_SECONDS: i64 = 120;

pub struct Notice {
    pub chat: ChatId,
    pub title: String,
    pub body: String,
    pub avatar: Option<String>,
}

pub enum StoreEvent {
    Incoming(Vec<Notice>),
    Ringing(Notice),
    Invite(String),
}

const RELOAD_AFTER: Duration = Duration::from_millis(400);
const PREFETCH_AFTER: Duration = Duration::from_millis(600);
const PREFETCHED_CHATS: usize = 8;
const PROTECT_AFTER: Duration = Duration::from_secs(3);
const TROUBLE_LINGERS: Duration = Duration::from_secs(30);
const EVENT_BATCH: usize = 256;
const SYNC_SILENT_FOR: Duration = Duration::from_secs(60);
const AUTO_DOWNLOAD_WINDOW: usize = 40;
const EXPIRY_CHECK: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AfterDownload {
    Show,
    Open,
    Play,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    Connecting,
    Online,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum CodeLink {
    #[default]
    Idle,
    Requesting,
    Shown(SharedString),
    Failed(SharedString),
}

struct Opened {
    db: Connection,
    chats: Vec<Chat>,
    contacts: Vec<(String, String, i64)>,
    searches: Vec<StoredSearch>,
    linked: bool,
    me: String,
    thread: Option<(ChatId, Vec<Message>)>,
    pins: Vec<Pin>,
    drafts: Vec<(String, String)>,
}

type Opening = async_channel::Receiver<Result<Opened, String>>;

static PRELOADED: Mutex<Option<Opening>> = Mutex::new(None);

/**
 * @name preload
 * @description Starts reading the chat list and the newest chat before there is a window, so the first frame can show them.
 *
 * @example
 * preload();
 */
pub fn preload() {
    *PRELOADED.lock().unwrap_or_else(PoisonError::into_inner) = Some(start_opening(messages_path()));
}

fn messages_path() -> PathBuf {
    db::data_dir().join("messages.db")
}

fn start_opening(path: PathBuf) -> Opening {
    let (sender, opening) = async_channel::bounded(1);
    std::thread::spawn(move || {
        sender.try_send(open_messages(&path)).ok();
    });
    opening
}

fn open_messages(path: &Path) -> Result<Opened, String> {
    crate::renamed::move_messages()?;
    let key = crate::security::data_key().map_err(|error| error.to_string())?;
    let db = db::open_secure(path, &key).map_err(|error| error.to_string())?;
    let cache = crate::folders::cache_folder();
    db::follow_media_folder(&db, &crate::renamed::former(&cache), &cache).map_err(|error| error.to_string())?;
    if let Err(error) = settle_expired(&db, crate::settings::read().keep_disappearing) {
        log::error!("could not remove disappearing messages: {error}");
    }
    let chats = db::load_chats(&db).map_err(|error| error.to_string())?;
    let contacts = db::load_contacts(&db).map_err(|error| error.to_string())?;
    let thread = first_chat(&chats).map(|id| {
        let messages = db::load_thread(&db, &id, db::FIRST_PAGE).map_err(|error| error.to_string())?;
        Ok::<_, String>((id, messages))
    });
    let thread = thread.transpose()?;
    let pins = match &thread {
        Some((id, _)) => crate::marked::load_pins(&db, id, chrono::Local::now().timestamp())
            .map_err(|error| error.to_string())?,
        None => Vec::new(),
    };
    Ok(Opened {
        linked: db::is_linked(&db),
        me: db::meta(&db, "my_name").unwrap_or_default(),
        thread,
        pins,
        searches: db::load_searches(&db).map_err(|error| error.to_string())?,
        drafts: db::load_drafts(&db).map_err(|error| error.to_string())?,
        db,
        chats,
        contacts,
    })
}

fn by_recency(a: &Chat, b: &Chat) -> std::cmp::Ordering {
    b.pinned.cmp(&a.pinned).then_with(|| b.last_at().cmp(&a.last_at()))
}

fn first_chat(chats: &[Chat]) -> Option<ChatId> {
    chats
        .iter()
        .filter(|chat| !chat.archived)
        .min_by(|a, b| by_recency(a, b))
        .map(|chat| chat.id.clone())
}

#[derive(Default)]
struct Touched {
    thread: bool,
    list: bool,
}

impl Touched {
    const EVERYTHING: Self = Self { thread: true, list: true };
    const LIST: Self = Self { thread: false, list: true };
    const NEITHER: Self = Self { thread: false, list: false };
}

pub struct Store {
    db: Option<Arc<Mutex<Connection>>>,
    db_path: PathBuf,
    bridge: Bridge,
    chats: Vec<Chat>,
    positions: HashMap<ChatId, usize>,
    contacts: Vec<(String, String, i64)>,
    contacts_revision: u64,
    searches: Vec<StoredSearch>,
    members: HashMap<ChatId, Vec<Member>>,
    current: Option<ChatId>,
    thread_revision: u64,
    content_revision: u64,
    list_revision: u64,
    thread_generations: HashMap<ChatId, u64>,
    refresh_generations: HashMap<ChatId, u64>,
    loading_threads: HashSet<ChatId>,
    loading_older: HashSet<ChatId>,
    loading_newer: HashSet<ChatId>,
    next_id: MessageId,
    drafts: HashMap<ChatId, SharedString>,
    linked: bool,
    qr: Option<SharedString>,
    code_link: CodeLink,
    code_turn: u64,
    link: Link,
    sync: HistorySync,
    me: SharedString,
    reload_pending: bool,
    after_download: HashMap<WireId, AfterDownload>,
    play_request: Option<(MessageId, SharedString)>,
    settings: Settings,
    error: Option<SharedString>,
    closed: Option<SharedString>,
    channels: (async_channel::Sender<Inbound>, async_channel::Receiver<Command>),
    stopped: Option<SharedString>,
    trouble: Option<SharedString>,
    call: Option<Call>,
    status_post: StatusPost,
    reload_generation: u64,
    pending_history_response: bool,
    history_requested: HashSet<ChatId>,
    history_exhausted: HashSet<ChatId>,
    newer_exhausted: HashSet<ChatId>,
    window_active: bool,
    read_held: bool,
    pending_receipts: HashMap<ChatId, usize>,
    pins: HashMap<ChatId, Vec<Pin>>,
    pin_generations: HashMap<ChatId, u64>,
    menu: chat_menu::MenuState,
    info: info::InfoState,
    receipts: receipts::ReceiptState,
    stickers: stickers::StickerShelf,
    profile: profile::Profile,
    snooze_wake: Option<Task<()>>,
}

impl EventEmitter<StoreEvent> for Store {}

#[derive(Default)]
pub struct FileDetails {
    pub voice: Option<VoiceNote>,
    pub caption: SharedString,
    pub reply: Option<MessageId>,
}

impl Store {
    pub fn new(settings: Settings, cx: &mut Context<Self>) -> Self {
        crate::plus::follow(&settings);
        let db_path = messages_path();
        let (inbound_tx, inbound_rx) = async_channel::unbounded();
        let (bridge, command_rx) = wa::command_channel();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = inbound_rx.recv().await {
                let mut events = vec![event];
                while events.len() < EVENT_BATCH
                    && let Ok(event) = inbound_rx.try_recv()
                {
                    events.push(event);
                }
                if this.update(cx, |store, cx| store.apply_all(events, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.on_app_quit(|_, _| {
            let finished = crate::worker::finished();
            async move {
                finished.recv().await.ok();
            }
        })
        .detach();
        let mut store = Self {
            db: None,
            db_path,
            bridge,
            chats: Vec::new(),
            positions: HashMap::new(),
            contacts: Vec::new(),
            contacts_revision: 0,
            searches: Vec::new(),
            members: HashMap::new(),
            current: None,
            thread_revision: 0,
            content_revision: 0,
            list_revision: 0,
            thread_generations: HashMap::new(),
            refresh_generations: HashMap::new(),
            loading_threads: Default::default(),
            loading_older: Default::default(),
            loading_newer: Default::default(),
            next_id: 0,
            drafts: HashMap::new(),
            linked: false,
            qr: None,
            code_link: CodeLink::Idle,
            code_turn: 0,
            link: Link::Connecting,
            sync: HistorySync::default(),
            me: SharedString::default(),
            reload_pending: false,
            after_download: HashMap::new(),
            play_request: None,
            settings,
            error: None,
            closed: None,
            channels: (inbound_tx, command_rx),
            stopped: None,
            trouble: None,
            call: None,
            status_post: StatusPost::Draft,
            reload_generation: 0,
            pending_history_response: false,
            history_requested: Default::default(),
            history_exhausted: Default::default(),
            newer_exhausted: Default::default(),
            window_active: true,
            read_held: false,
            pending_receipts: HashMap::new(),
            pins: HashMap::new(),
            pin_generations: HashMap::new(),
            menu: Default::default(),
            info: Default::default(),
            receipts: Default::default(),
            stickers: Default::default(),
            profile: Default::default(),
            snooze_wake: None,
        };
        store.schedule_notification_snooze(cx);
        store.open_database(cx);
        store
    }

    /**
     * @name open_database
     * @description Opens the local messages in the background and then connects to WhatsApp. Call it again to retry after a failure.
     *
     * @example
     * store.open_database(cx);
     */
    pub fn open_database(&mut self, cx: &mut Context<Self>) {
        self.closed = None;
        self.changed(cx);
        let preloaded = PRELOADED.lock().unwrap_or_else(PoisonError::into_inner).take();
        let opening = preloaded.unwrap_or_else(|| start_opening(self.db_path.clone()));
        if let Ok(opened) = opening.try_recv() {
            self.initialize(opened, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let opened = opening
                .recv()
                .await
                .unwrap_or_else(|_| Err("the message database could not be read".to_string()));
            this.update(cx, |store, cx| store.initialize(opened, cx)).ok();
        })
        .detach();
    }

    fn initialize(&mut self, opened: Result<Opened, String>, cx: &mut Context<Self>) {
        match opened {
            Ok(opened) => {
                self.db = Some(Arc::new(Mutex::new(opened.db)));
                self.chats = opened.chats;
                self.index_chats();
                self.contacts = opened.contacts;
                self.searches = opened.searches;
                self.drafts = opened
                    .drafts
                    .into_iter()
                    .map(|(chat, text)| (chat.into(), text.into()))
                    .collect();
                self.contacts_revision = self.contacts_revision.wrapping_add(1);
                self.linked = opened.linked;
                self.me = opened.me.into();
                if let Some((id, mut messages)) = opened.thread {
                    self.assign_ids(&mut messages);
                    if let Some(chat) = self.chat_mut(&id) {
                        chat.messages = messages;
                        chat.loaded = true;
                    }
                    self.pins.insert(id.clone(), opened.pins);
                    self.current = Some(id);
                }
                self.thread_revision = self.thread_revision.wrapping_add(1);
                if let Some(id) = self.current.clone() {
                    self.auto_download(&id, cx);
                }
                self.connect();
                self.prepare_for_use(cx);
                self.reload_stickers(cx);
            }
            Err(error) => {
                log::error!("could not open the message database: {error}");
                self.closed = Some(format!("Reason: {error}").into());
            }
        }
        self.changed(cx);
    }

    fn connect(&self) {
        let (inbound, commands) = self.channels.clone();
        wa::start(inbound, commands);
    }

    /**
     * @name retry_connection
     * @description Starts the WhatsApp connection again after it stopped. Commands sent in between are still waiting.
     *
     * @example
     * store.retry_connection(cx);
     */
    pub fn retry_connection(&mut self, cx: &mut Context<Self>) {
        if self.stopped.take().is_some() {
            self.link = Link::Connecting;
            self.connect();
            self.changed(cx);
        }
    }

    /**
     * @name stopped
     * @description Says why Kwebbol gave up on the WhatsApp connection, if it did.
     *
     * @example
     * let offline = store.stopped().is_some();
     */
    pub fn stopped(&self) -> Option<&SharedString> {
        self.stopped.as_ref()
    }

    fn prepare_for_use(&self, cx: &mut Context<Self>) {
        crate::search_index::start(&self.db_path);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EXPIRY_CHECK).await;
                let swept = this.update(cx, |store, cx| {
                    store.drop_ended_pins(cx);
                    store.refresh_mutes(cx);
                    store.refresh_notification_snooze(cx);
                    store.sweep_expired(cx);
                });
                if swept.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PREFETCH_AFTER).await;
            this.update(cx, |store, cx| {
                for id in store.visible(Filter::All, "").into_iter().take(PREFETCHED_CHATS) {
                    store.prefetch(&id, cx);
                }
            })
            .ok();
            cx.background_executor()
                .spawn(async {
                    crate::emoji::all();
                })
                .await;
            cx.background_executor().timer(PROTECT_AFTER).await;
            let protected = cx.background_executor().spawn(async { protect_cache() }).await;
            if let Err(error) = protected {
                this.update(cx, |store, cx| {
                    store.report_error(format!("Could not encrypt your downloaded media: {error}"), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    fn sweep_expired(&self, cx: &mut Context<Self>) {
        let Some(db) = self.db.clone() else {
            return;
        };
        let keep = self.settings.keep_disappearing;
        let (sender, swept) = async_channel::bounded(1);
        crate::worker::run_later(move || {
            let db = db.lock().unwrap_or_else(PoisonError::into_inner);
            sender.try_send(settle_expired(&db, keep)).ok();
        });
        cx.spawn(async move |this, cx| match swept.recv().await {
            Ok(Ok(gone)) if !gone.is_empty() => {
                this.update(cx, |store, cx| store.forget_expired(gone, cx)).ok();
            }
            Ok(Err(error)) => log::error!("could not remove disappearing messages: {error}"),
            _ => {}
        })
        .detach();
    }

    fn forget_expired(&mut self, gone: Vec<(String, String)>, cx: &mut Context<Self>) {
        let mut by_chat: HashMap<String, HashSet<String>> = HashMap::new();
        for (chat, wire_id) in gone {
            by_chat.entry(chat).or_default().insert(wire_id);
        }
        let expired = |message: &Message, wires: &HashSet<String>| {
            message.wire_id.as_ref().is_some_and(|wire| wires.contains(wire.as_str()))
        };
        for (id, wires) in &by_chat {
            if let Some(chat) = self.chat_mut(id) {
                chat.messages.retain(|message| !expired(message, wires));
                if chat.preview.as_ref().is_some_and(|preview| expired(preview, wires)) {
                    chat.preview = None;
                }
            }
        }
        if self.current.as_ref().is_some_and(|current| by_chat.contains_key(current.as_str())) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.schedule_reload(false, cx);
        self.changed(cx);
    }

    fn forget_removed(&mut self, id: &str, wire_ids: &[String], gone: bool) {
        self.next_thread_generation(id);
        self.next_refresh_generation(id);
        self.loading_threads.remove(id);
        self.history_requested.remove(id);
        if gone {
            self.chats.retain(|chat| chat.id.as_ref() != id);
            self.index_chats();
            self.drafts.remove(id);
            self.members.remove(id);
            self.info.forget(id);
            self.pins.remove(id);
            self.pending_receipts.remove(id);
            self.history_exhausted.remove(id);
            self.newer_exhausted.remove(id);
        } else if let Some(chat) = self.chat_mut(id) {
            let wire_ids: HashSet<&str> = wire_ids.iter().map(String::as_str).collect();
            let removed = |message: &Message| {
                message
                    .wire_id
                    .as_ref()
                    .is_some_and(|wire| wire_ids.contains(wire.as_str()))
            };
            chat.messages.retain(|message| !removed(message));
            if chat.preview.as_ref().is_some_and(removed) {
                chat.preview = None;
            }
        }
        if self.current.as_deref() == Some(id) {
            if gone {
                self.current = None;
            }
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
    }

    fn index_chats(&mut self) {
        self.positions = self
            .chats
            .iter()
            .enumerate()
            .map(|(ix, chat)| (chat.id.clone(), ix))
            .collect();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.touch(Touched::EVERYTHING, cx);
    }

    fn touch(&mut self, touched: Touched, cx: &mut Context<Self>) {
        if touched.thread {
            self.content_revision = self.content_revision.wrapping_add(1);
        }
        if touched.list {
            self.list_revision = self.list_revision.wrapping_add(1);
        }
        cx.notify();
    }

    /**
     * @name content_revision
     * @description A revision that changes when something in the open chat may look different.
     *
     * @example
     * let revision = store.content_revision();
     */
    pub fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /**
     * @name list_revision
     * @description A revision that changes when something in the chat list may look different.
     *
     * @example
     * let revision = store.list_revision();
     */
    pub fn list_revision(&self) -> u64 {
        self.list_revision
    }

    /**
     * @name opening
     * @description Whether the local messages are still being read after the start.
     *
     * @example
     * if store.opening() { println!("Reading messages"); }
     */
    pub fn opening(&self) -> bool {
        self.db.is_none() && self.closed.is_none()
    }

    /**
     * @name closed
     * @description Says why the local messages could not be opened, if they could not.
     *
     * @example
     * if let Some(reason) = store.closed() { println!("{reason}"); }
     */
    pub fn closed(&self) -> Option<&SharedString> {
        self.closed.as_ref()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /**
     * @name preview_settings
     * @description Changes settings on screen without writing the file, for changes that follow the pointer.
     *
     * @example
     * store.preview_settings(|settings| settings.drag_sidebar(400.), cx);
     */
    pub fn preview_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.changed(cx);
    }

    pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let started_minimized = self.settings.start_minimized;
        let hid_online = self.settings.hide_online;
        change(&mut self.settings);
        settings::apply(&self.settings);
        crate::plus::follow(&self.settings);
        if self.settings.hide_online != hid_online {
            self.bridge.send(Command::Presence {
                hidden: self.settings.hide_online,
            });
        }
        let settings = self.settings.clone();
        self.write("Could not save settings", cx, move || {
            settings::save_to(&settings::settings_path(), &settings).map_err(|error| error.to_string())
        });
        if self.settings.start_minimized != started_minimized
            && let Err(error) = crate::autostart::sync(self.settings.start_minimized)
        {
            self.error = Some(format!("Could not change what starts at login: {error}").into());
        }
        self.schedule_notification_snooze(cx);
        self.changed(cx);
    }

    /**
     * @name snooze_notifications
     * @description Mutes notifications until the chosen time, or turns them off permanently.
     *
     * @example
     * store.snooze_notifications(NotificationSnooze::Hour1, cx);
     */
    pub fn snooze_notifications(&mut self, choice: NotificationSnooze, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        self.update_settings(
            |settings| match choice {
                NotificationSnooze::Off => {
                    settings.notifications = false;
                    settings.notifications_muted_until = None;
                }
                timed => {
                    settings.notifications = true;
                    settings.notifications_muted_until = timed.ends(now);
                }
            },
            cx,
        );
    }

    /**
     * @name enable_notifications
     * @description Turns notifications back on and clears any active timed mute.
     *
     * @example
     * store.enable_notifications(cx);
     */
    pub fn enable_notifications(&mut self, cx: &mut Context<Self>) {
        self.update_settings(
            |settings| {
                settings.notifications = true;
                settings.notifications_muted_until = None;
            },
            cx,
        );
    }

    /**
     * @name toggle_notifications
     * @description Turns notifications off when active, or back on when muted or off.
     *
     * @example
     * store.toggle_notifications(cx);
     */
    pub fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        self.update_settings(|settings| settings.toggle_notifications(now), cx);
    }

    fn schedule_notification_snooze(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        let Some(until) = self.settings.snooze_until(now) else {
            self.snooze_wake = None;
            return;
        };
        let wait = Duration::from_secs((until - now).max(1) as u64);
        self.snooze_wake = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |store, cx| store.refresh_notification_snooze(cx)).ok();
        }));
    }

    pub(crate) fn refresh_notification_snooze(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        if self.settings.clear_expired_snooze(now) {
            self.snooze_wake = None;
            let settings = self.settings.clone();
            self.write("Could not save settings", cx, move || {
                settings::save_to(&settings::settings_path(), &settings).map_err(|error| error.to_string())
            });
            self.changed(cx);
        }
    }

    fn write(
        &self,
        problem: &'static str,
        cx: &mut Context<Self>,
        job: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        let (sender, written) = async_channel::bounded(1);
        crate::worker::run_later(move || {
            sender.try_send(job()).ok();
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = written.recv().await {
                this.update(cx, |store, cx| store.report_error(format!("{problem}: {error}"), cx)).ok();
            }
        })
        .detach();
    }

    /**
     * @name error
     * @description Returns the current user-visible application error, if one is active.
     *
     * @example
     * if let Some(error) = store.error() { println!("{error}"); }
     */
    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    /**
     * @name clear_error
     * @description Clears the current user-visible application error.
     *
     * @example
     * store.clear_error(cx);
     */
    pub fn clear_error(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.changed(cx);
    }

    /**
     * @name report_error
     * @description Shows an operation failure in the application's alert banner.
     *
     * @example
     * store.report_error("Could not save the file", cx);
     */
    pub fn report_error(&mut self, error: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        self.changed(cx);
    }

    pub fn linked(&self) -> bool {
        self.linked
    }

    /**
     * @name call
     * @description The call that is ringing or running, if there is one.
     *
     * @example
     * if let Some(call) = store.call() { println!("{}", call.chat); }
     */
    pub fn call(&self) -> Option<&Call> {
        self.call.as_ref()
    }

    /**
     * @name start_call
     * @description Calls the person in the open chat. Does nothing in groups or during another call.
     *
     * @example
     * store.start_call(cx);
     */
    pub fn start_call(&mut self, cx: &mut Context<Self>) {
        if self.stopped.is_some() {
            self.report_error("Could not start the call. Connect to WhatsApp first.", cx);
            return;
        }
        let Some(chat) = self.current().filter(|chat| !chat.group && self.call.is_none()) else {
            return;
        };
        self.bridge.send(Command::StartCall {
            chat: chat.id.to_string(),
            microphone: self.settings.microphone.clone(),
        });
        self.changed(cx);
    }

    /**
     * @name answer_call
     * @description Answers the ringing call with audio.
     *
     * @example
     * store.answer_call(cx);
     */
    pub fn answer_call(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.call.as_mut()
            && let CallPhase::Ringing { call_id, .. } = &call.phase
        {
            self.bridge.send(Command::AcceptCall {
                call_id: call_id.clone(),
                microphone: self.settings.microphone.clone(),
            });
            call.phase = CallPhase::Connecting;
            self.changed(cx);
        }
    }

    /**
     * @name end_call
     * @description Declines a ringing call or hangs up the current one.
     *
     * @example
     * store.end_call(cx);
     */
    pub fn end_call(&mut self, cx: &mut Context<Self>) {
        let Some(call) = self.call.take() else {
            return;
        };
        self.bridge.send(match call.phase {
            CallPhase::Ringing { call_id, .. } => Command::RejectCall { call_id },
            _ => Command::EndCall,
        });
        self.changed(cx);
    }

    /**
     * @name toggle_call_mute
     * @description Mutes or unmutes the microphone in the current call.
     *
     * @example
     * store.toggle_call_mute(cx);
     */
    pub fn toggle_call_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.call.as_mut() {
            call.muted = !call.muted;
            self.bridge.send(Command::SetCallMuted(call.muted));
            self.changed(cx);
        }
    }

    /**
     * @name status_post
     * @description How far the last status post got.
     *
     * @example
     * let sending = *store.status_post() == StatusPost::Sending;
     */
    pub fn status_post(&self) -> &StatusPost {
        &self.status_post
    }

    /**
     * @name post_status
     * @description Posts a text status that only the given contacts can see.
     *
     * @example
     * store.post_status("On holiday".into(), vec!["31612345678@s.whatsapp.net".into()], cx);
     */
    pub fn post_status(&mut self, text: String, recipients: Vec<String>, cx: &mut Context<Self>) {
        if self.status_post == StatusPost::Sending {
            return;
        }
        self.status_post = StatusPost::Sending;
        self.bridge.send(Command::SendStatus { text, recipients });
        self.changed(cx);
    }

    /**
     * @name reset_status_post
     * @description Clears the result of the last status post, unless it is still being sent.
     *
     * @example
     * store.reset_status_post(cx);
     */
    pub fn reset_status_post(&mut self, cx: &mut Context<Self>) {
        if self.status_post != StatusPost::Sending {
            self.status_post = StatusPost::Draft;
            self.changed(cx);
        }
    }

    fn apply_call(&mut self, update: CallUpdate, cx: &mut Context<Self>) {
        match update {
            CallUpdate::Ringing { call_id, chat, video } => {
                let title = self.chat_label(&chat);
                let avatar = self
                    .chat(&chat)
                    .and_then(|chat| chat.avatar.as_ref())
                    .map(|path| path.to_string());
                let chat = ChatId::from(chat);
                self.call = Some(Call {
                    chat: chat.clone(),
                    phase: CallPhase::Ringing { call_id, video },
                    muted: false,
                });
                cx.emit(StoreEvent::Ringing(Notice {
                    chat,
                    title: title.to_string(),
                    body: if video { "Incoming video call" } else { "Incoming voice call" }.to_string(),
                    avatar,
                }));
            }
            CallUpdate::Calling { chat } => {
                self.call = Some(Call {
                    chat: chat.into(),
                    phase: CallPhase::Calling,
                    muted: false,
                });
            }
            CallUpdate::Connected => {
                if let Some(call) = self.call.as_mut() {
                    call.phase = CallPhase::Connected(Instant::now());
                }
            }
            CallUpdate::Muted(muted) => {
                if let Some(call) = self.call.as_mut() {
                    call.muted = muted;
                }
            }
            CallUpdate::Ended => self.call = None,
        }
    }

    /**
     * @name chat_label
     * @description The name to show for a chat or contact, falling back to the phone number.
     *
     * @example
     * let name = store.chat_label("31612345678@s.whatsapp.net");
     */
    pub fn chat_label(&self, id: &str) -> SharedString {
        if let Some(chat) = self.chat(id) {
            return chat.name.clone();
        }
        self.contacts
            .iter()
            .find(|(jid, name, _)| jid == id && !name.is_empty())
            .map(|(_, name, _)| SharedString::from(name))
            .unwrap_or_else(|| crate::model::phone_label(id).into())
    }

    pub fn qr(&self) -> Option<&SharedString> {
        self.qr.as_ref()
    }

    pub fn link(&self) -> Link {
        self.link
    }

    pub fn code_link(&self) -> &CodeLink {
        &self.code_link
    }

    /**
     * @name request_link_code
     * @description Asks WhatsApp for a code that links Kwebbol to the phone with this number.
     *
     * @example
     * store.request_link_code("31612345678".into(), cx);
     */
    pub fn request_link_code(&mut self, number: String, cx: &mut Context<Self>) {
        self.set_code_link(CodeLink::Requesting);
        self.bridge.send(Command::LinkWithPhone { number });
        self.changed(cx);
    }

    /**
     * @name cancel_link_code
     * @description Drops the linking code and connects again, so there is a fresh QR code to scan.
     *
     * @example
     * store.cancel_link_code(cx);
     */
    pub fn cancel_link_code(&mut self, cx: &mut Context<Self>) {
        if self.code_link != CodeLink::Idle {
            self.set_code_link(CodeLink::Idle);
            self.qr = None;
            self.bridge.send(Command::CancelPhoneLink);
            self.changed(cx);
        }
    }

    fn set_code_link(&mut self, code_link: CodeLink) {
        self.code_link = code_link;
        self.code_turn = self.code_turn.wrapping_add(1);
    }

    // Some stream errors leave the connection open, so no reconnect clears their notice.
    fn expire_trouble(&mut self, message: &SharedString, cx: &mut Context<Self>) {
        if matches!(self.link, Link::Online) && self.trouble.as_ref() == Some(message) {
            self.trouble = None;
            if self.error.as_ref() == Some(message) {
                self.error = None;
            }
            self.changed(cx);
        }
    }

    fn fail_link_code(&mut self, problem: impl Into<SharedString>) {
        if matches!(self.code_link, CodeLink::Requesting | CodeLink::Shown(_)) {
            self.set_code_link(CodeLink::Failed(problem.into()));
        }
    }

    fn show_link_code(&mut self, code: String, valid_for: Duration, cx: &mut Context<Self>) {
        if self.code_link != CodeLink::Requesting {
            return;
        }
        self.set_code_link(CodeLink::Shown(code.into()));
        let turn = self.code_turn;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(valid_for).await;
            this.update(cx, |store, cx| {
                if store.code_turn == turn {
                    store.fail_link_code("That code expired. Get a new one.");
                    store.changed(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn syncing(&self) -> Option<Option<u32>> {
        self.sync.running()
    }

    pub fn me(&self) -> &SharedString {
        &self.me
    }

    /**
     * @name database_path
     * @description The path used by background database readers.
     *
     * @example
     * let path = store.database_path();
     */
    pub fn database_path(&self) -> &Path {
        &self.db_path
    }

    /**
     * @name thread_revision
     * @description A revision that changes when the visible thread row structure changes.
     *
     * @example
     * let revision = store.thread_revision();
     */
    pub fn thread_revision(&self) -> u64 {
        self.thread_revision
    }

    /**
     * @name contacts_revision
     * @description A revision that changes when the cached contacts change.
     *
     * @example
     * let revision = store.contacts_revision();
     */
    pub fn contacts_revision(&self) -> u64 {
        self.contacts_revision
    }

    pub fn current_id(&self) -> Option<&ChatId> {
        self.current.as_ref()
    }

    pub fn current(&self) -> Option<&Chat> {
        self.current.as_ref().and_then(|id| self.chat(id))
    }

    pub fn chat(&self, id: &str) -> Option<&Chat> {
        self.positions.get(id).and_then(|&ix| self.chats.get(ix))
    }

    fn chat_mut(&mut self, id: &str) -> Option<&mut Chat> {
        self.positions.get(id).and_then(|&ix| self.chats.get_mut(ix))
    }

    pub fn draft(&self, id: &str) -> Option<&SharedString> {
        self.drafts.get(id)
    }

    pub fn chat_count(&self) -> usize {
        self.chats.len()
    }

    pub fn unread_chats(&self) -> usize {
        self.chats.iter().filter(|chat| chat.unread > 0 && !chat.archived).count()
    }

    /**
     * @name tray_snapshot
     * @description Builds the current system tray state from unmuted unread chats, call state, connection state, and notification settings.
     *
     * @example
     * let snapshot = store.tray_snapshot();
     */
    pub fn tray_snapshot(&self) -> Snapshot {
        let mut unread_list: Vec<&Chat> = self
            .chats
            .iter()
            .filter(|chat| chat.unread > 0 && !chat.archived && !chat.muted)
            .collect();
        unread_list.sort_by(|a, b| b.last_at().cmp(&a.last_at()));
        let unread = unread_list.len();
        let unread_chats = unread_list
            .into_iter()
            .take(MAX_UNREAD_ITEMS)
            .map(|chat| UnreadChat {
                id: chat.id.to_string(),
                name: chat.name.to_string(),
                unread: chat.unread,
                preview: chat.last().and_then(message_preview),
            })
            .collect();
        let connection = if self.opening() {
            ConnectionState::Connecting
        } else if let Some(error) = self.stopped.as_ref().or(self.error.as_ref()) {
            ConnectionState::Error(error.to_string())
        } else if !self.linked {
            ConnectionState::NotLinked
        } else if self.link == Link::Connecting {
            ConnectionState::Connecting
        } else if let Some(progress) = self.sync.running() {
            ConnectionState::Syncing(progress)
        } else {
            ConnectionState::Online
        };
        let call = self.call.as_ref().map(|call| {
            let name = self.chat_label(&call.chat).to_string();
            match call.phase {
                CallPhase::Ringing { video, .. } => CallState::Ringing { name, video },
                _ => CallState::Active {
                    name,
                    muted: call.muted,
                },
            }
        });
        Snapshot {
            unread,
            unread_chats,
            notifications: self.settings.notifications,
            notifications_muted_until: self.settings.notifications_muted_until,
            notification_previews: self.settings.notification_previews,
            window_active: self.window_active,
            linked: self.linked,
            connection,
            call,
        }
    }

    pub fn group_chats(&self) -> usize {
        self.chats.iter().filter(|chat| chat.group && !chat.archived).count()
    }

    pub fn visible(&self, filter: Filter, query: &str) -> Vec<ChatId> {
        self.visible_chats(filter, query).into_iter().map(|chat| chat.id.clone()).collect()
    }

    /**
     * @name visible_chats
     * @description The chats in a filter that match a search, pinned ones first and then the newest.
     *
     * @example
     * let chats = store.visible_chats(Filter::All, "lot");
     */
    pub fn visible_chats(&self, filter: Filter, query: &str) -> Vec<&Chat> {
        let query = query.trim().to_lowercase();
        let mut chats: Vec<&Chat> = self
            .chats
            .iter()
            .filter(|chat| query.is_empty() || chat.name.to_lowercase().contains(&query))
            .filter(|chat| match filter {
                Filter::All => !chat.archived,
                Filter::Groups => chat.group && !chat.archived,
                Filter::Unread => {
                    !chat.archived && (chat.unread > 0 || self.current.as_ref() == Some(&chat.id))
                }
                Filter::Archived => chat.archived,
            })
            .collect();
        chats.sort_by(|a, b| by_recency(a, b));
        chats
    }

    fn assign_ids(&mut self, messages: &mut [Message]) {
        for message in messages {
            self.next_id += 1;
            message.id = self.next_id;
        }
    }

    fn load_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.db.is_none() || self.chat(id).is_none() {
            return;
        }
        let id = id.to_string();
        let query_id = id.clone();
        let path = self.db_path.clone();
        let generation = self.next_thread_generation(&id);
        self.loading_threads.insert(id.clone().into());
        self.load_pins(&id, cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread(db, &query_id, db::FIRST_PAGE))
                })
                .await;
            this.update(cx, |store, cx| store.apply_thread_load(id, generation, result, cx)).ok();
        })
        .detach();
    }

    /**
     * @name prefetch
     * @description Loads the newest messages of a chat that is likely to be opened next.
     *
     * @example
     * store.prefetch("31612345678@s.whatsapp.net", cx);
     */
    pub fn prefetch(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.loading_threads.contains(id) && self.chat(id).is_some_and(|chat| !chat.loaded) {
            self.load_thread(id, cx);
        }
    }

    fn next_thread_generation(&mut self, id: &str) -> u64 {
        let generation = self.thread_generations.entry(id.into()).or_default();
        *generation = generation.wrapping_add(1);
        *generation
    }

    fn next_refresh_generation(&mut self, id: &str) -> u64 {
        let generation = self.refresh_generations.entry(id.into()).or_default();
        *generation = generation.wrapping_add(1);
        *generation
    }

    fn apply_thread_load(
        &mut self,
        id: String,
        generation: u64,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.thread_generations.get(id.as_str()) != Some(&generation) {
            return;
        }
        self.loading_threads.remove(id.as_str());
        let mut messages = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not load chat history: {error}");
                return;
            }
        };
        self.assign_ids(&mut messages);
        if let Some(chat) = self.chat(&id) {
            let newest = messages.last().map(|message| message.sent_at);
            let mut shown: HashMap<&WireId, &Message> = chat
                .messages
                .iter()
                .filter_map(|message| Some((message.wire_id.as_ref()?, message)))
                .collect();
            for message in &mut messages {
                if let Some(old) = message.wire_id.as_ref().and_then(|wire| shown.remove(wire)) {
                    message.id = old.id;
                    keep_transfer(message, old);
                }
            }
            messages.extend(
                chat.messages
                    .iter()
                    .filter(|message| match &message.wire_id {
                        None => true,
                        Some(wire) => shown.contains_key(wire) && Some(message.sent_at) >= newest,
                    })
                    .cloned(),
            );
        }
        if let Some(chat) = self.chat_mut(&id) {
            chat.messages = messages;
            chat.loaded = true;
        }
        if let Some(count) = self.pending_receipts.remove(id.as_str()) {
            self.send_receipts(&id, count);
        }
        self.newer_exhausted.remove(id.as_str());
        if self.current.as_deref() != Some(id.as_str()) {
            return;
        }
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.auto_download(&id, cx);
        self.changed(cx);
    }

    /**
     * @name seek_message
     * @description Loads a bounded conversation page around a stored message.
     *
     * @example
     * store.seek_message("wire-id".into(), cx);
     */
    pub fn seek_message(&mut self, wire_id: String, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.db.is_none() {
            return;
        }
        let path = self.db_path.clone();
        let query_id = id.to_string();
        let generation = self.next_thread_generation(&id);
        self.loading_threads.remove(&id);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread_around(db, &query_id, &wire_id, 40, 40))
                })
                .await;
            this.update(cx, |store, cx| store.apply_seek(id, generation, result, cx)).ok();
        })
        .detach();
    }

    fn apply_seek(
        &mut self,
        id: ChatId,
        generation: u64,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.thread_generations.get(id.as_str()) != Some(&generation) {
            return;
        }
        let mut messages = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not jump to the selected message: {error}");
                return;
            }
        };
        if messages.is_empty() {
            return;
        }
        if let Some(chat) = self.chat(&id) {
            messages.extend(chat.messages.iter().filter(|message| message.wire_id.is_none()).cloned());
        }
        self.assign_ids(&mut messages);
        if let Some(chat) = self.chat_mut(&id) {
            chat.messages = messages;
            chat.loaded = true;
        }
        self.newer_exhausted.remove(&id);
        if self.current.as_ref() == Some(&id) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.auto_download(&id, cx);
        self.changed(cx);
    }

    fn refresh_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.chat(id).filter(|chat| chat.loaded) else {
            self.load_thread(id, cx);
            return;
        };
        let wire_ids: Vec<String> = chat
            .messages
            .iter()
            .filter_map(|message| message.wire_id.as_ref().map(ToString::to_string))
            .collect();
        self.load_pins(id, cx);
        if wire_ids.is_empty() {
            return;
        }
        let id = id.to_string();
        let path = self.db_path.clone();
        let query_id = id.clone();
        let generation = self.next_refresh_generation(&id);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_messages(db, &query_id, &wire_ids))
                })
                .await;
            this.update(cx, |store, cx| store.apply_thread_refresh(id, generation, result, cx)).ok();
        })
        .detach();
    }

    fn apply_thread_refresh(
        &mut self,
        id: String,
        generation: u64,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.refresh_generations.get(id.as_str()) != Some(&generation) {
            return;
        }
        let refreshed = match result {
            Ok(messages) => messages
                .into_iter()
                .filter_map(|message| {
                    let wire = message.wire_id.as_ref()?.to_string();
                    Some((wire, message))
                })
                .collect::<HashMap<_, _>>(),
            Err(error) => {
                log::error!("could not refresh the open chat: {error}");
                return;
            }
        };
        if let Some(chat) = self.chat_mut(&id) {
            for message in &mut chat.messages {
                let Some(wire) = message.wire_id.as_ref() else {
                    continue;
                };
                if let Some(mut updated) = refreshed.get(wire.as_ref()).cloned() {
                    updated.id = message.id;
                    keep_transfer(&mut updated, message);
                    *message = updated;
                }
            }
        }
        self.changed(cx);
    }

    fn auto_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.settings.auto_download_photos {
            return;
        }
        let wanted: Vec<(WireId, MessageId)> = self
            .chat(id)
            .map(|chat| {
                chat.messages
                    .iter()
                    .rev()
                    .take(AUTO_DOWNLOAD_WINDOW)
                    .filter(|m| matches!(m.media, Media::Photo | Media::Sticker))
                    .filter(|m| {
                        m.attachment
                            .as_ref()
                            .is_some_and(|a| a.path.is_none() && a.transfer == Transfer::Idle)
                    })
                    .filter_map(|m| Some((m.wire_id.clone()?, m.id)))
                    .collect()
            })
            .unwrap_or_default();
        for (_, message) in wanted {
            self.download(message, AfterDownload::Show, cx);
        }
    }

    pub fn take_play_request(&mut self) -> Option<(MessageId, SharedString)> {
        self.play_request.take()
    }

    pub fn download(&mut self, message: MessageId, after: AfterDownload, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        let name = match &found.media {
            Media::File(file) => Some(file.name.to_string()),
            _ => None,
        };
        let Some(attachment) = found.attachment.as_mut() else {
            return;
        };
        if let Some(path) = attachment.path.clone() {
            self.finish(message, after, path, cx);
            return;
        }
        if attachment.transfer == Transfer::Loading {
            self.after_download.insert(wire_id, after);
            return;
        }
        attachment.transfer = Transfer::Loading;
        self.after_download.insert(wire_id.clone(), after);
        self.bridge.send(Command::Download {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            name,
        });
    }

    /**
     * @name open_outside
     * @description Opens a downloaded file or a URL in another app, without holding up the window. A link to join a group stays in Kwebbol.
     *
     * @example
     * store.open_outside("https://example.com".into(), cx);
     */
    pub fn open_outside(&self, target: SharedString, cx: &mut Context<Self>) {
        if let Some(code) = invite_code(&target) {
            cx.emit(StoreEvent::Invite(code.to_string()));
            return;
        }
        cx.spawn(async move |this, cx| {
            let opened = cx.background_executor().spawn(async move { open_path(&target) }).await;
            if let Err(error) = opened {
                this.update(cx, |store, cx| store.report_error(error, cx)).ok();
            }
        })
        .detach();
    }

    fn finish(&mut self, message: MessageId, after: AfterDownload, path: SharedString, cx: &mut Context<Self>) {
        match after {
            AfterDownload::Show => {}
            AfterDownload::Open => self.open_outside(path, cx),
            AfterDownload::Play => self.play_request = Some((message, path)),
        }
    }

    pub fn open(&mut self, id: ChatId, draft: SharedString, cx: &mut Context<Self>) {
        if self.current.as_ref() != Some(&id) {
            if let Some(previous) = self.current.clone() {
                self.keep_draft(&previous, draft);
            }
            self.current = Some(id.clone());
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        if self.chat(&id).is_some_and(|chat| chat.loaded) {
            self.auto_download(&id, cx);
        } else {
            self.prefetch(&id, cx);
        }
        self.mark_read(&id);
        self.bridge.send(Command::Watch { chat: id.to_string() });
        if self.chat(&id).is_some_and(|chat| chat.group) && !self.members.contains_key(&id) {
            self.bridge.send(Command::FetchMembers { chat: id.to_string() });
        }
        self.changed(cx);
    }

    /**
     * @name members
     * @description The other members of the open group, to mention them. Empty until WhatsApp has sent them.
     *
     * @example
     * let members = store.members();
     */
    pub fn members(&self) -> &[Member] {
        self.current
            .as_ref()
            .and_then(|id| self.members.get(id))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn archived_count(&self) -> usize {
        self.chats.iter().filter(|chat| chat.archived).count()
    }

    /**
     * @name has_visible_chats
     * @description Checks whether the unarchived chat list contains any chat.
     *
     * @example
     * let has_chats = store.has_visible_chats();
     */
    pub fn has_visible_chats(&self) -> bool {
        self.chats.iter().any(|chat| !chat.archived)
    }

    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.db.is_none()
            || self.loading_older.contains(&id)
            || self.history_requested.contains(&id)
            || !self.history_requested.is_empty()
            || self.history_exhausted.contains(&id)
        {
            return;
        }
        self.load_older_page(id, false, cx);
    }

    fn load_older_page(&mut self, id: ChatId, server_response: bool, cx: &mut Context<Self>) {
        let Some(anchor) = self
            .chat(&id)
            .and_then(|chat| chat.messages.iter().find_map(|message| message.wire_id.as_ref()))
            .map(ToString::to_string)
        else {
            return;
        };
        self.loading_older.insert(id.clone());
        let path = self.db_path.clone();
        let query_id = id.to_string();
        let query_anchor = anchor.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread_before(db, &query_id, &query_anchor, db::THREAD_LIMIT))
                })
                .await;
            this.update(cx, |store, cx| store.apply_older(id, anchor, result, server_response, cx)).ok();
        })
        .detach();
    }

    fn apply_older(
        &mut self,
        id: ChatId,
        anchor: String,
        result: Result<Vec<Message>, String>,
        server_response: bool,
        cx: &mut Context<Self>,
    ) {
        self.loading_older.remove(&id);
        let mut older = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not load older messages: {error}");
                return;
            }
        };
        if older.is_empty() {
            // The phone needs a real message to count back from. A chat of only group lines has none.
            let anchored = self.chat(&id).is_some_and(|chat| {
                chat.messages
                    .iter()
                    .any(|message| message.wire_id.is_some() && !matches!(message.media, Media::Notice(_)))
            });
            if server_response || !anchored {
                self.history_exhausted.insert(id);
            } else if self.history_requested.insert(id.clone()) {
                self.bridge.send(Command::FetchOlder { chat: id.to_string() });
            }
            return;
        }
        self.history_requested.remove(&id);
        self.assign_ids(&mut older);
        let Some(chat) = self.chat_mut(&id) else {
            return;
        };
        let current_anchor = chat.messages.iter().find_map(|message| message.wire_id.as_ref());
        if current_anchor.is_none_or(|wire| wire.as_ref() != anchor) {
            return;
        }
        older.append(&mut chat.messages);
        chat.messages = older;
        if self.current.as_ref() == Some(&id) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.changed(cx);
    }

    /**
     * @name load_newer
     * @description Loads the next stored page after the visible chat messages.
     *
     * @example
     * store.load_newer(cx);
     */
    pub fn load_newer(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.db.is_none() || self.loading_newer.contains(&id) || self.newer_exhausted.contains(&id) {
            return;
        }
        let Some(anchor) = self
            .chat(&id)
            .and_then(|chat| chat.messages.iter().rev().find_map(|message| message.wire_id.as_ref()))
            .map(ToString::to_string)
        else {
            return;
        };
        self.loading_newer.insert(id.clone());
        let path = self.db_path.clone();
        let query_id = id.to_string();
        let query_anchor = anchor.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread_after(db, &query_id, &query_anchor, db::THREAD_LIMIT))
                })
                .await;
            this.update(cx, |store, cx| store.apply_newer(id, anchor, result, cx)).ok();
        })
        .detach();
    }

    fn apply_newer(
        &mut self,
        id: ChatId,
        anchor: String,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        self.loading_newer.remove(&id);
        let mut newer = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not load newer messages: {error}");
                return;
            }
        };
        if newer.is_empty() {
            self.newer_exhausted.insert(id);
            return;
        }
        self.assign_ids(&mut newer);
        let Some(chat) = self.chat_mut(&id) else {
            return;
        };
        let current_anchor = chat.messages.iter().rev().find_map(|message| message.wire_id.as_ref());
        if current_anchor.is_none_or(|wire| wire.as_ref() != anchor) {
            return;
        }
        let mut pending = Vec::new();
        chat.messages.retain(|message| {
            if message.wire_id.is_none() {
                pending.push(message.clone());
                false
            } else {
                true
            }
        });
        chat.messages.append(&mut newer);
        chat.messages.append(&mut pending);
        if self.current.as_ref() == Some(&id) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.changed(cx);
    }

    pub fn set_typing(&mut self, typing: bool) {
        if self.settings.hide_typing {
            return;
        }
        if let Some(id) = &self.current {
            self.bridge.send(Command::Typing {
                chat: id.to_string(),
                typing,
            });
        }
    }

    pub fn toggle_archive(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        let mut archived = false;
        if let Some(chat) = self.chat_mut(&id) {
            chat.archived = !chat.archived;
            archived = chat.archived;
        }
        self.bridge.send(Command::Archive {
            chat: id.to_string(),
            archived,
        });
        self.changed(cx);
    }

    pub fn logout(&mut self) {
        self.bridge.send(Command::Logout);
    }

    /**
     * @name is_saved_contact
     * @description Whether this person is in your contacts.
     *
     * @example
     * let saved = store.is_saved_contact("31612345678@s.whatsapp.net");
     */
    pub fn is_saved_contact(&self, jid: &str) -> bool {
        self.contacts.iter().any(|(known, _, rank)| known == jid && *rank == NameRank::Contact as i64)
    }

    /**
     * @name save_contact
     * @description Adds a person to your contacts, here and on your phone, and shows it at once.
     *
     * @example
     * store.save_contact("31612345678@s.whatsapp.net".to_string(), "Lotte".to_string(), cx);
     */
    pub fn save_contact(&mut self, jid: String, name: String, cx: &mut Context<Self>) {
        self.contacts.retain(|(known, _, _)| *known != jid);
        self.contacts.push((jid.clone(), name.clone(), NameRank::Contact as i64));
        self.contacts_revision = self.contacts_revision.wrapping_add(1);
        if let Some(chat) = self.chat_mut(&jid).filter(|chat| !chat.group) {
            chat.initials = crate::model::initials(&name);
            chat.name = name.clone().into();
        }
        self.bridge.send(Command::SaveContact { jid, name });
        self.changed(cx);
    }

    pub fn start_chat(&mut self, jid: String, name: String, cx: &mut Context<Self>) -> ChatId {
        let id: ChatId = jid.clone().into();
        if self.chat(&jid).is_none() {
            let label = if name.is_empty() { crate::model::phone_label(&jid) } else { name };
            self.chats.push(Chat {
                id: id.clone(),
                initials: crate::model::initials(&label),
                tint: crate::model::tint_for(&jid),
                name: label.into(),
                group: jid.ends_with("@g.us"),
                status: if jid.ends_with("@g.us") {
                    "Group".into()
                } else {
                    crate::model::phone_label(&jid).into()
                },
                pinned: false,
                muted: false,
                unread: 0,
                typing: false,
                archived: false,
                avatar: None,
                presence: None,
                preview: None,
                messages: Vec::new(),
                loaded: true,
                timer: 0,
                muted_until: None,
            });
            self.index_chats();
        }
        self.changed(cx);
        id
    }

    /**
     * @name searches
     * @description The recent and saved searches, the last used first.
     *
     * @example
     * let recent = searches::recent(store.searches(), 5);
     */
    pub fn searches(&self) -> &[StoredSearch] {
        &self.searches
    }

    /**
     * @name change_searches
     * @description Changes the recent and saved searches and stores them in the encrypted database.
     *
     * @example
     * store.change_searches(clear_recent, cx);
     */
    pub fn change_searches(&mut self, change: impl FnOnce(&mut Vec<StoredSearch>), cx: &mut Context<Self>) {
        let before = self.searches.clone();
        change(&mut self.searches);
        let Some(db) = self.db.clone().filter(|_| self.searches != before) else {
            return;
        };
        let searches = self.searches.clone();
        self.write("Could not save your searches", cx, move || {
            let db = db.lock().map_err(|_| "the message database is unavailable".to_string())?;
            db::store_searches(&db, &searches).map_err(|error| error.to_string())
        });
        self.touch(Touched::LIST, cx);
    }

    /**
     * @name private_names
     * @description The names of the chats with one person.
     *
     * @example
     * let names = store.private_names();
     */
    pub fn private_names(&self) -> Vec<String> {
        self.chats_by_recency()
            .filter(|chat| !chat.group)
            .map(|chat| chat.name.to_string())
            .collect()
    }

    /**
     * @name chat_names
     * @description The names of all chats, the most recent first.
     *
     * @example
     * let names = store.chat_names();
     */
    pub fn chat_names(&self) -> Vec<String> {
        self.chats_by_recency().map(|chat| chat.name.to_string()).collect()
    }

    fn chats_by_recency(&self) -> impl Iterator<Item = &Chat> {
        let mut chats: Vec<&Chat> = self.chats.iter().collect();
        chats.sort_by(|a, b| by_recency(a, b));
        chats.into_iter()
    }

    /**
     * @name people_names
     * @description The names of people in private chats and of saved contacts, each once.
     *
     * @example
     * let names = store.people_names();
     */
    pub fn people_names(&self) -> Vec<String> {
        let mut known = HashSet::new();
        self.private_names()
            .into_iter()
            .chain(self.contacts.iter().map(|(_, name, _)| name.clone()))
            .filter(|name| known.insert(name.clone()))
            .collect()
    }

    /**
     * @name contacts
     * @description Searches the in-memory contact index for names or phone numbers.
     *
     * @example
     * let matches = store.contacts("lot");
     */
    pub fn contacts(&self, query: &str) -> Vec<(String, String)> {
        let query = query.trim().to_lowercase();
        let mut contacts: Vec<&(String, String, i64)> = self
            .contacts
            .iter()
            .filter(|(jid, name, _)| {
                query.is_empty() || name.to_lowercase().contains(&query) || jid.to_lowercase().contains(&query)
            })
            .collect();
        contacts.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
        contacts
            .into_iter()
            .take(40)
            .map(|(jid, name, _)| (jid.clone(), name.clone()))
            .collect()
    }

    pub fn edit(&mut self, message: MessageId, text: SharedString, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let text: SharedString = text.trim().to_string().into();
        if text.is_empty() {
            return;
        }
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message && m.sender.is_me()) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        found.text = text.clone();
        found.edited = true;
        found.link.take_if(|link| !text.contains(&*link.domain));
        self.bridge.send(Command::Edit {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            text: text.to_string(),
        });
        self.changed(cx);
    }

    pub fn delete(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message && m.sender.is_me()) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        found.revoked = true;
        found.text = SharedString::default();
        found.media = Media::None;
        found.attachment = None;
        found.link = None;
        self.bridge.send(Command::Revoke {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
        });
        self.forget_pin(&chat_id, &wire_id);
        self.changed(cx);
    }

    /**
     * @name keep_draft
     * @description Remembers the unsent text of a chat, also after quitting. Blank text forgets it. It stays on this computer.
     *
     * @example
     * store.keep_draft(&chat, "See you at".into());
     */
    pub fn keep_draft(&mut self, id: &str, text: SharedString) {
        let text = if text.trim().is_empty() {
            SharedString::default()
        } else {
            text
        };
        if self.drafts.get(id).cloned().unwrap_or_default() == text {
            return;
        }
        if text.is_empty() {
            self.drafts.remove(id);
        } else {
            self.drafts.insert(id.to_string().into(), text.clone());
        }
        let Some(db) = self.db.clone() else {
            return;
        };
        let id = id.to_string();
        crate::worker::run_later(move || {
            let db = db.lock().unwrap_or_else(PoisonError::into_inner);
            if let Err(error) = db::save_draft(&db, &id, &text) {
                log::error!("could not keep a draft: {error}");
            }
        });
    }

    /**
     * @name set_window_active
     * @description Tells the store whether the window has the focus. While it does not, messages in the open chat stay unread; once it does again, they are marked as read.
     *
     * @example
     * store.set_window_active(window.is_window_active(), cx);
     */
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if active
            && std::mem::take(&mut self.read_held)
            && let Some(id) = self.current.clone()
            && self.mark_read(&id)
        {
            self.touch(Touched::LIST, cx);
        }
    }

    fn mark_read(&mut self, id: &str) -> bool {
        let window_active = self.window_active;
        let Some(chat) = self.chat_mut(id) else {
            return false;
        };
        if chat.unread == 0 {
            return false;
        }
        if !window_active {
            self.read_held = true;
            return false;
        }
        self.clear_unread(id)
    }

    fn clear_unread(&mut self, id: &str) -> bool {
        let Some(chat) = self.chat_mut(id).filter(|chat| chat.unread > 0) else {
            return false;
        };
        let unread = chat.unread as usize;
        let loaded = chat.loaded;
        chat.unread = 0;
        let flags = (chat.pinned, chat.muted);
        if loaded {
            self.send_receipts(id, unread);
        } else {
            *self.pending_receipts.entry(id.into()).or_default() += unread;
        }
        if let Some(db) = self.db.clone() {
            let id = id.to_string();
            crate::worker::run_later(move || {
                let db = db.lock().unwrap_or_else(PoisonError::into_inner);
                db::set_flags(&db, &id, flags.0, flags.1, 0).ok();
            });
        }
        true
    }

    /**
     * @name read_chat
     * @description Marks a chat as read because you asked for it, also while the window is in the background.
     *
     * @example
     * store.read_chat(&chat, cx);
     */
    pub fn read_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.clear_unread(id) {
            self.prefetch(id, cx);
            self.changed(cx);
        }
    }

    /**
     * @name reply_to_chat
     * @description Sends a text to a chat that does not have to be open, and marks it as read. A draft in that chat stays.
     *
     * @example
     * store.reply_to_chat(&chat, "On my way".into(), cx);
     */
    pub fn reply_to_chat(&mut self, id: &str, text: SharedString, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        self.prefetch(id, cx);
        if self.send_text(id.to_string().into(), text, None, Vec::new(), None, cx) {
            self.read_chat(id, cx);
        } else {
            self.report_error("Could not send your reply. The chat is not there anymore.".to_string(), cx);
        }
    }

    fn send_receipts(&self, id: &str, count: usize) {
        let Some(chat) = self.chat(id) else {
            return;
        };
        let items: Vec<(String, Option<String>)> = chat
            .messages
            .iter()
            .rev()
            .filter(|m| !m.sender.is_me() && !matches!(m.media, Media::Notice(_)))
            .take(count)
            .filter_map(|m| {
                let wire = m.wire_id.as_ref()?.to_string();
                let sender = chat.group.then(|| m.sender_jid.as_ref().map(|s| s.to_string())).flatten();
                Some((wire, sender))
            })
            .collect();
        if count > 0 {
            self.bridge.send(Command::MarkRead {
                chat: id.to_string(),
                items,
            });
        }
    }

    fn persist_flags(&mut self, id: &str, cx: &mut Context<Self>) {
        let (Some(db), Some(chat)) = (self.db.clone(), self.chat(id)) else {
            return;
        };
        let (pinned, muted, unread) = (chat.pinned, chat.muted, chat.unread);
        let id = id.to_string();
        self.write("Could not save this chat's settings", cx, move || {
            let db = db.lock().unwrap_or_else(PoisonError::into_inner);
            db::set_flags(&db, &id, pinned, muted, unread).map_err(|error| error.to_string())
        });
    }

    pub fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        let mut pinned = false;
        if let Some(chat) = self.chat_mut(&id) {
            chat.pinned = !chat.pinned;
            pinned = chat.pinned;
        }
        self.persist_flags(&id, cx);
        self.bridge.send(Command::Pin {
            chat: id.to_string(),
            pinned,
        });
        self.changed(cx);
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let muted = self.current().is_some_and(|chat| chat.muted);
        self.mute((!muted).then_some(MuteFor::Always), cx);
    }

    pub fn mark_unread(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if let Some(chat) = self.chat_mut(&id) {
            chat.unread = chat.unread.max(1);
        }
        self.persist_flags(&id, cx);
        self.bridge.send(Command::MarkUnread { chat: id.to_string() });
        self.changed(cx);
    }

    pub fn send(
        &mut self,
        text: SharedString,
        reply: Option<MessageId>,
        mentions: Vec<Member>,
        link: Option<LinkPreview>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chat_id) = self.current.clone() else {
            return false;
        };
        self.send_text(chat_id, text, reply, mentions, link, cx)
    }

    fn send_text(
        &mut self,
        chat_id: ChatId,
        text: SharedString,
        reply: Option<MessageId>,
        mentions: Vec<Member>,
        link: Option<LinkPreview>,
        cx: &mut Context<Self>,
    ) -> bool {
        let text: SharedString = text.trim().to_string().into();
        if text.is_empty() {
            return false;
        }
        self.next_id += 1;
        let local = self.next_id;
        let Some(chat) = self.chat_mut(&chat_id) else {
            return false;
        };
        let (quote_target, local_quote) = quoted(chat, reply);
        let mentioned = wire_text(&text, &mentions).1;
        let mentions: Vec<Member> = mentions
            .into_iter()
            .filter(|member| mentioned.contains(&member.jid.to_string()))
            .collect();
        chat.messages.push(Message {
            id: local,
            wire_id: None,
            sender: Sender::Me,
            sender_jid: None,
            sent_at: now(),
            text: text.clone(),
            media: Media::None,
            link: link.clone(),
            quote: local_quote,
            delivery: Delivery::Pending,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: mentions
                .iter()
                .map(|member| Mention {
                    name: member.name.clone(),
                    me: false,
                })
                .collect(),
            starred: false,
        });
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.bridge.send(Command::Send {
            chat: chat_id.to_string(),
            text: text.to_string(),
            local,
            quote: quote_target,
            mentions,
            link,
        });
        self.changed(cx);
        true
    }

    pub fn send_file(&mut self, chat_id: &ChatId, path: &Path, details: FileDetails, cx: &mut Context<Self>) -> bool {
        let FileDetails { voice, caption, reply } = details;
        let caption: SharedString = caption.trim().to_string().into();
        // WhatsApp audio has no caption, so the text follows as its own message.
        let (caption, follow_up) = if voice.is_none() && crate::audio::is_audio(path) {
            (SharedString::default(), caption)
        } else {
            (caption, SharedString::default())
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let media = match voice.clone() {
            Some(note) => Media::Voice(note),
            None if crate::files::is_photo(path) => Media::Photo,
            None if crate::video::is_video(path) => Media::Video {
                seconds: 0,
                gif: crate::video::is_gif(path),
            },
            None => Media::File(FileInfo {
                name: name.into(),
                meta: SharedString::default(),
            }),
        };
        self.next_id += 1;
        let local = self.next_id;
        let path_text = path.to_string_lossy().to_string();
        let Some(chat) = self.chat_mut(chat_id) else {
            return false;
        };
        let (quote_target, local_quote) = quoted(chat, reply);
        chat.messages.push(Message {
            id: local,
            wire_id: None,
            sender: Sender::Me,
            sender_jid: None,
            sent_at: now(),
            text: caption.clone(),
            media,
            link: None,
            quote: local_quote,
            delivery: Delivery::Pending,
            attachment: Some(Attachment {
                width: 0,
                height: 0,
                thumb: None,
                path: Some(path_text.clone().into()),
                transfer: Transfer::Idle,
            }),
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        });
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.bridge.send(Command::SendFile {
            chat: chat_id.to_string(),
            path: path_text,
            voice,
            caption: caption.to_string(),
            quote: quote_target,
            local,
        });
        self.send_text(chat_id.clone(), follow_up, None, Vec::new(), None, cx);
        self.changed(cx);
        true
    }

    /**
     * @name send_card
     * @description Sends a poll, contact or location and shows it in the chat at once.
     *
     * @example
     * store.send_card(&chat, Media::Location { lat: 52.37, lng: 4.89 }, cx);
     */
    pub fn send_card(&mut self, chat_id: &ChatId, media: Media, cx: &mut Context<Self>) {
        self.next_id += 1;
        let local = self.next_id;
        let Some(chat) = self.chat_mut(chat_id) else {
            return;
        };
        chat.messages.push(Message {
            id: local,
            wire_id: None,
            sender: Sender::Me,
            sender_jid: None,
            sent_at: now(),
            text: SharedString::default(),
            media: media.clone(),
            link: None,
            quote: None,
            delivery: Delivery::Pending,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        });
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.bridge.send(Command::SendCard {
            chat: chat_id.to_string(),
            media,
            local,
        });
        self.changed(cx);
    }

    /**
     * @name forward
     * @description Sends a copy of a message in the open chat to other chats, marked as forwarded, and returns how many copies went out.
     *
     * @example
     * let sent = store.forward(message.id, &[chat_id], cx);
     */
    pub fn forward(&mut self, message: MessageId, targets: &[ChatId], cx: &mut Context<Self>) -> usize {
        let Some(from) = self.current.clone() else {
            return 0;
        };
        let Some(source) = self
            .chat(&from)
            .and_then(|chat| chat.messages.iter().find(|m| m.id == message))
            .filter(|m| m.can_forward())
            .cloned()
        else {
            return 0;
        };
        let Some(wire_id) = source.wire_id.clone() else {
            return 0;
        };
        let has_file = !matches!(source.media, Media::None);
        let mut sent = 0;
        for target in targets {
            self.next_id += 1;
            let local = self.next_id;
            let attachment = has_file.then(|| match source.attachment.clone() {
                Some(attachment) => Attachment {
                    transfer: Transfer::Idle,
                    ..attachment
                },
                None => Attachment {
                    width: 0,
                    height: 0,
                    thumb: None,
                    path: None,
                    transfer: Transfer::Idle,
                },
            });
            let file = has_file.then(|| wa::ForwardFile {
                path: attachment.as_ref().and_then(|a| a.path.as_ref()).map(ToString::to_string),
                name: match &source.media {
                    Media::File(file) => Some(file.name.to_string()),
                    _ => None,
                },
                voice: match &source.media {
                    Media::Voice(note) => Some(note.clone()),
                    _ => None,
                },
            });
            let Some(chat) = self.chat_mut(target) else {
                continue;
            };
            chat.messages.push(Message {
                id: local,
                wire_id: None,
                sender: Sender::Me,
                sender_jid: None,
                sent_at: now(),
                text: source.text.clone(),
                media: source.media.clone(),
                link: None,
                quote: None,
                delivery: Delivery::Pending,
                attachment,
                edited: false,
                revoked: false,
                reactions: Vec::new(),
                mentions: Vec::new(),
                starred: false,
            });
            self.bridge.send(Command::Forward {
                chat: target.to_string(),
                from: from.to_string(),
                wire_id: wire_id.to_string(),
                text: source.text.to_string(),
                file,
                local,
            });
            sent += 1;
        }
        if targets.contains(&from) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.changed(cx);
        sent
    }

    pub fn retry(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat
            .messages
            .iter_mut()
            .find(|m| m.id == message && m.delivery == Delivery::Failed && m.wire_id.is_none())
        else {
            return;
        };
        let command = match (&found.media, found.attachment.as_ref().and_then(|a| a.path.clone())) {
            (Media::Sticker, Some(path)) => Command::Sticker(wa::StickerRequest::Send {
                chat: chat_id.to_string(),
                path: path.to_string(),
                local: message,
                quote: None,
            }),
            (Media::None, _) => Command::Send {
                chat: chat_id.to_string(),
                text: found.text.to_string(),
                local: message,
                quote: None,
                mentions: Vec::new(),
                link: found.link.clone(),
            },
            (media, Some(path)) => Command::SendFile {
                chat: chat_id.to_string(),
                path: path.to_string(),
                voice: match media {
                    Media::Voice(note) => Some(note.clone()),
                    _ => None,
                },
                caption: found.text.to_string(),
                quote: None,
                local: message,
            },
            (media @ (Media::Poll(_) | Media::Contact { .. } | Media::Location { .. }), None) => Command::SendCard {
                chat: chat_id.to_string(),
                media: media.clone(),
                local: message,
            },
            _ => return,
        };
        found.delivery = Delivery::Pending;
        self.bridge.send(command);
        self.changed(cx);
    }

    pub fn react(&mut self, message: MessageId, emoji: &str, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        let removing = found.reactions.iter().any(|r| r.mine && r.emoji.as_ref() == emoji);
        for reaction in found.reactions.iter_mut().filter(|r| r.mine) {
            reaction.count = reaction.count.saturating_sub(1);
            reaction.mine = false;
        }
        found.reactions.retain(|r| r.count > 0);
        if !removing {
            match found.reactions.iter_mut().find(|r| r.emoji.as_ref() == emoji) {
                Some(reaction) => {
                    reaction.count += 1;
                    reaction.mine = true;
                }
                None => found.reactions.push(Reaction {
                    emoji: emoji.to_string().into(),
                    count: 1,
                    mine: true,
                }),
            }
        }
        self.bridge.send(Command::React {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            emoji: if removing { String::new() } else { emoji.to_string() },
        });
        self.changed(cx);
    }

    pub fn vote(&mut self, message: MessageId, option: usize, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        let Media::Poll(poll) = &mut found.media else {
            return;
        };
        let was_mine = poll.options.get(option).is_some_and(|o| o.mine);
        if !poll.multiple {
            for other in poll.options.iter_mut().filter(|o| o.mine) {
                other.mine = false;
                other.votes = other.votes.saturating_sub(1);
            }
        }
        if let Some(choice) = poll.options.get_mut(option) {
            if was_mine && poll.multiple {
                choice.mine = false;
                choice.votes = choice.votes.saturating_sub(1);
            } else if !was_mine {
                choice.mine = true;
                choice.votes += 1;
            }
        }
        let selected: Vec<String> = poll
            .options
            .iter()
            .filter(|o| o.mine)
            .map(|o| o.name.to_string())
            .collect();
        self.bridge.send(Command::Vote {
            chat: chat_id.to_string(),
            poll_id: wire_id.to_string(),
            options: selected,
        });
        self.changed(cx);
    }

    fn apply_all(&mut self, events: Vec<Inbound>, cx: &mut Context<Self>) {
        let mut touched = Touched::default();
        for event in events {
            let next = self.touched_by(&event);
            touched.thread |= next.thread;
            touched.list |= next.list;
            self.apply(event, cx);
        }
        self.touch(touched, cx);
    }

    fn touched_by(&self, event: &Inbound) -> Touched {
        let in_chat = |chat: &str| Touched {
            thread: self.current.as_deref() == Some(chat),
            list: true,
        };
        match event {
            Inbound::Connecting
            | Inbound::Online
            | Inbound::Syncing(_)
            | Inbound::Synced
            | Inbound::Stopped(_)
            | Inbound::Me(_) => Touched::LIST,
            Inbound::Presence { .. }
            | Inbound::LinkCode { .. }
            | Inbound::LinkCodeFailed(_)
            | Inbound::Reload
            | Inbound::History
            | Inbound::Thread(_)
            | Inbound::Error(_)
            | Inbound::Trouble(_)
            | Inbound::Call(_)
            | Inbound::Members { .. }
            | Inbound::MembersChanged(_)
            | Inbound::Info(_)
            | Inbound::Profile(_)
            | Inbound::Recipients { .. }
            | Inbound::Stickers
            | Inbound::StatusPosted(_) => Touched::NEITHER,
            Inbound::Avatar { chat, .. }
            | Inbound::Receipt { chat, .. }
            | Inbound::Typing { chat, .. }
            | Inbound::SendResult { chat, .. } => in_chat(chat),
            Inbound::FileSent { chat, .. } | Inbound::Downloaded { chat, .. } => Touched {
                list: false,
                ..in_chat(chat)
            },
            Inbound::Qr(_)
            | Inbound::Linked
            | Inbound::LoggedOut
            | Inbound::Messages(_)
            | Inbound::Changed(_)
            | Inbound::Removed { .. }
            | Inbound::Restore(_)
            | Inbound::ChatMenu(_) => Touched::EVERYTHING,
        }
    }

    fn apply(&mut self, event: Inbound, cx: &mut Context<Self>) {
        match event {
            Inbound::Qr(code) => {
                self.linked = false;
                self.qr = Some(code.into());
            }
            Inbound::Linked => {
                self.linked = true;
                self.qr = None;
                self.set_code_link(CodeLink::Idle);
            }
            Inbound::LinkCode { code, valid_for } => self.show_link_code(code, valid_for, cx),
            Inbound::LinkCodeFailed(problem) => self.fail_link_code(problem),
            Inbound::Connecting => {
                self.link = Link::Connecting;
                if !self.linked && matches!(self.code_link, CodeLink::Shown(_)) {
                    self.fail_link_code("The connection dropped, so that code no longer works. Get a new one.");
                }
            }
            Inbound::Online => {
                self.link = Link::Online;
                if let Some(trouble) = self.trouble.take()
                    && self.error.as_ref() == Some(&trouble)
                {
                    self.error = None;
                }
                self.bridge.send(Command::FetchAvatars);
                self.refresh_people();
                if let Some(id) = &self.current {
                    self.bridge.send(Command::Watch { chat: id.to_string() });
                }
            }
            Inbound::Presence { chat, text } => {
                if let Some(chat) = self.chat_mut(&chat) {
                    chat.presence = text.map(SharedString::from);
                }
            }
            Inbound::Avatar { chat, path } => {
                if let Some(chat) = self.chat_mut(&chat) {
                    chat.avatar = path.map(Into::into);
                }
            }
            Inbound::Members { chat, members } => {
                self.members.insert(chat.into(), members);
            }
            Inbound::MembersChanged(chat) => {
                self.follow_members(&chat);
                if self.members.contains_key(chat.as_str())
                    || self.current.as_deref() == Some(chat.as_str())
                {
                    self.bridge.send(Command::FetchMembers { chat });
                }
            }
            Inbound::LoggedOut => {
                self.members.clear();
                self.linked = false;
                self.qr = None;
                self.set_code_link(CodeLink::Idle);
                self.chats.clear();
                self.positions.clear();
                self.contacts.clear();
                self.searches.clear();
                self.contacts_revision = self.contacts_revision.wrapping_add(1);
                self.current = None;
                self.drafts.clear();
                self.call = None;
                self.status_post = StatusPost::Draft;
                self.sync.finish();
                self.history_requested.clear();
                self.history_exhausted.clear();
                self.newer_exhausted.clear();
                self.pins.clear();
                self.menu = Default::default();
                self.info = Default::default();
                self.receipts = Default::default();
                self.stickers = Default::default();
                self.profile = Default::default();
                self.me = SharedString::default();
                self.thread_revision = self.thread_revision.wrapping_add(1);
            }
            Inbound::Syncing(progress) => {
                let turn = self.sync.update(progress);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SYNC_SILENT_FOR).await;
                    this.update(cx, |store, cx| {
                        store.sync.give_up(turn);
                        store.touch(Touched::LIST, cx);
                    })
                    .ok();
                })
                .detach();
            }
            Inbound::Synced => {
                self.sync.finish();
                self.bridge.send(Command::RetryReads);
                self.reload_stickers(cx);
            }
            Inbound::Me(name) => self.me = name.into(),
            Inbound::Messages(messages) => {
                let used_sticker = messages
                    .iter()
                    .any(|stored| stored.message.sender.is_me() && matches!(stored.message.media, Media::Sticker));
                if used_sticker {
                    self.reload_stickers(cx);
                }
                self.receive(messages, cx)
            }
            Inbound::FileSent {
                chat,
                local,
                media,
                video,
            } => {
                if let Some(chat_state) = self.chat_mut(&chat)
                    && let Some(message) = chat_state.messages.iter_mut().find(|m| m.id == local)
                {
                    message.media = media;
                    if let (Some(attachment), Some(video)) = (message.attachment.as_mut(), video) {
                        attachment.width = video.width;
                        attachment.height = video.height;
                        attachment.thumb = crate::model::thumbnail(&video.frame);
                    }
                }
            }
            Inbound::SendResult {
                chat,
                local,
                wire_id,
                sent_at,
            } => {
                let mut changed = false;
                if let Some(chat_state) = self.chat_mut(&chat)
                    && let Some(message) = chat_state.messages.iter_mut().find(|m| m.id == local)
                {
                    message.sent_at = local_time(sent_at);
                    changed = true;
                    match wire_id {
                        Some(id) => {
                            message.wire_id = Some(id.into());
                            message.delivery = message.delivery.max_with(Delivery::Sent);
                        }
                        None => message.delivery = Delivery::Failed,
                    }
                }
                if changed && self.current.as_deref() == Some(chat.as_str()) {
                    self.thread_revision = self.thread_revision.wrapping_add(1);
                }
            }
            Inbound::Receipt { chat, ids, delivery } => {
                self.follow_receipts(&chat, &ids, cx);
                if let Some(chat) = self.chat_mut(&chat) {
                    let matches = |m: &Message| {
                        m.sender.is_me()
                            && m.wire_id.as_ref().is_some_and(|w| ids.iter().any(|id| id == w.as_ref()))
                    };
                    for message in chat.messages.iter_mut().filter(|m| matches(m)) {
                        message.delivery = message.delivery.max_with(delivery);
                    }
                    if let Some(preview) = chat.preview.as_mut().filter(|m| matches(m)) {
                        preview.delivery = preview.delivery.max_with(delivery);
                    }
                }
            }
            Inbound::Typing { chat, typing } => {
                let changed = self.chat(&chat).is_some_and(|chat| chat.typing != typing);
                if let Some(chat) = self.chat_mut(&chat) {
                    chat.typing = typing;
                }
                if changed && self.current.as_deref() == Some(chat.as_str()) {
                    self.thread_revision = self.thread_revision.wrapping_add(1);
                }
            }
            Inbound::Removed {
                chat,
                wire_ids,
                gone,
            } => {
                self.forget_removed(&chat, &wire_ids, gone);
                self.schedule_reload(false, cx);
            }
            Inbound::Restore(chat) => self.restore_removed(&chat, cx),
            Inbound::Reload => self.schedule_reload(false, cx),
            Inbound::History => {
                self.schedule_reload(true, cx);
                self.reload_stickers(cx);
            }
            Inbound::Error(message) => self.error = Some(message.into()),
            Inbound::Stopped(reason) => {
                self.stopped = Some(reason.into());
                self.fail_link_code("Kwebbol is not connected to WhatsApp. Connect first, then get a code.");
            }
            Inbound::Trouble(message) => {
                let message: SharedString = message.into();
                self.trouble = Some(message.clone());
                self.error = self.trouble.clone();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(TROUBLE_LINGERS).await;
                    this.update(cx, |store, cx| store.expire_trouble(&message, cx)).ok();
                })
                .detach();
            }
            Inbound::Call(update) => self.apply_call(update, cx),
            Inbound::StatusPosted(posted) => {
                self.status_post = match posted {
                    Ok(people) => StatusPost::Posted(people),
                    Err(error) => StatusPost::Failed(error.into()),
                };
            }
            Inbound::Thread(chat) => {
                if self.chat(&chat).is_some_and(|c| c.loaded) {
                    self.refresh_thread(&chat, cx);
                }
            }
            Inbound::Changed(changes) => {
                let keep_deleted = self.settings.keep_deleted;
                for change in changes {
                    if let Some(chat) = self.chat_mut(&change.chat) {
                        let targets = chat
                            .messages
                            .iter_mut()
                            .chain(chat.preview.as_mut())
                            .filter(|m| m.wire_id.as_deref() == Some(change.wire_id.as_str()));
                        for message in targets {
                            if change.revoked && keep_deleted && !message.sender.is_me() {
                                message.revoked = true;
                            } else if change.revoked {
                                message.revoked = true;
                                message.text = SharedString::default();
                                message.media = Media::None;
                                message.attachment = None;
                                message.link = None;
                                message.quote = None;
                            } else if let Some(text) = &change.text {
                                message.edited = true;
                                message.text = text.clone().into();
                                message.link.take_if(|link| !text.contains(&*link.domain));
                            }
                        }
                    }
                    if change.revoked {
                        self.forget_pin(&change.chat, &change.wire_id);
                    } else if self.pins.contains_key(change.chat.as_str()) {
                        self.load_pins(&change.chat, cx);
                    }
                }
            }
            Inbound::Downloaded { chat, wire_id, path } => {
                let after = self.after_download.remove(wire_id.as_str());
                let mut finished = None;
                if let Some(chat) = self.chat_mut(&chat)
                    && let Some(message) = chat
                        .messages
                        .iter_mut()
                        .find(|m| m.wire_id.as_deref() == Some(wire_id.as_str()))
                    && let Some(attachment) = message.attachment.as_mut()
                {
                    match path {
                        Some(path) => {
                            let path = SharedString::from(path);
                            attachment.path = Some(path.clone());
                            attachment.transfer = Transfer::Idle;
                            finished = Some((message.id, path));
                        }
                        None => attachment.transfer = Transfer::Failed,
                    }
                }
                if let (Some((message, path)), Some(after)) = (finished, after) {
                    self.finish(message, after, path, cx);
                }
            }
            Inbound::ChatMenu(answer) => self.apply_menu(answer),
            Inbound::Info(answer) => self.apply_info(answer),
            Inbound::Stickers => self.reload_stickers(cx),
            Inbound::Recipients { chat, wire_id, failed } => {
                self.apply_recipients(&chat, &wire_id, failed, cx)
            }
            Inbound::Profile(answer) => self.apply_profile(answer),
        }
    }

    fn receive(&mut self, messages: Vec<StoredMessage>, cx: &mut Context<Self>) {
        self.end_mutes();
        let current = self.current.clone();
        let mut read_now = Vec::new();
        let mut notices = Vec::new();
        let mut current_thread_changed = false;
        let fresh_after = chrono::Local::now().timestamp() - NOTIFY_WITHIN_SECONDS;
        for stored in messages {
            self.next_id += 1;
            self.newer_exhausted.remove(stored.chat.as_str());
            let mut message = stored.message;
            message.id = self.next_id;
            let is_current = current.as_deref() == Some(stored.chat.as_str());
            let Some(chat) = self.chat_mut(&stored.chat) else {
                self.schedule_reload(false, cx);
                continue;
            };
            if chat.typing && is_current {
                current_thread_changed = true;
            }
            chat.typing = false;
            let last_loaded_wire = chat.messages.iter().rev().find_map(|item| item.wire_id.as_ref());
            let tail_loaded = chat
                .preview
                .as_ref()
                .and_then(|preview| preview.wire_id.as_ref())
                .is_none_or(|preview_wire| Some(preview_wire) == last_loaded_wire);
            let duplicate = message.wire_id.as_ref().is_some_and(|wire| {
                chat.messages
                    .iter()
                    .rev()
                    .take(80)
                    .any(|m| m.wire_id.as_ref() == Some(wire))
            });
            if duplicate {
                continue;
            }
            let from_someone =
                !message.sender.is_me() && !matches!(message.media, Media::Notice(_));
            if from_someone {
                if is_current {
                    read_now.push(stored.chat.clone());
                }
                chat.unread += 1;
            }
            if from_someone
                && !chat.muted
                && crate::model::unix_seconds(message.sent_at) >= fresh_after
            {
                let title = if chat.group {
                    format!("{} · {}", message.sender.label(), chat.name)
                } else {
                    chat.name.to_string()
                };
                let body = message_preview(&message).unwrap_or_default();
                notices.push(Notice {
                    chat: chat.id.clone(),
                    title,
                    body,
                    avatar: chat.avatar.as_ref().map(|path| path.to_string()),
                });
            }
            chat.preview = Some(message.clone());
            if chat.loaded && tail_loaded {
                chat.messages.push(message);
                current_thread_changed |= is_current;
            }
        }
        read_now.dedup();
        for chat in read_now {
            self.mark_read(&chat);
        }
        if let Some(id) = current {
            self.auto_download(&id, cx);
        }
        if current_thread_changed {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        if !notices.is_empty() {
            cx.emit(StoreEvent::Incoming(notices));
        }
    }

    fn schedule_reload(&mut self, history_response: bool, cx: &mut Context<Self>) {
        self.pending_history_response |= history_response;
        if self.reload_pending {
            return;
        }
        self.reload_pending = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RELOAD_AFTER).await;
            this.update(cx, |store, cx| {
                store.reload_pending = false;
                let history_response = std::mem::take(&mut store.pending_history_response);
                store.reload(history_response, cx);
            })
            .ok();
        })
        .detach();
    }

    fn reload(&mut self, history_response: bool, cx: &mut Context<Self>) {
        if self.db.is_none() {
            return;
        }
        self.reload_generation = self.reload_generation.wrapping_add(1);
        let generation = self.reload_generation;
        let path = self.db_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| Ok((db::load_chats(db)?, db::load_contacts(db)?)))
                })
                .await;
            this.update(cx, |store, cx| {
                if store.reload_generation == generation {
                    store.apply_reload(result, history_response, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply_reload(
        &mut self,
        result: Result<(Vec<Chat>, Vec<(String, String, i64)>), String>,
        history_response: bool,
        cx: &mut Context<Self>,
    ) {
        let history_chats: HashSet<ChatId> = if history_response {
            self.history_requested.drain().collect()
        } else {
            Default::default()
        };
        let (chats, contacts) = match result {
            Ok(result) => result,
            Err(error) => {
                log::error!("could not reload the chat list: {error}");
                return;
            }
        };
        let first_chats = self.chats.is_empty();
        let mut previous: HashMap<ChatId, Chat> = std::mem::replace(&mut self.chats, chats)
            .into_iter()
            .map(|chat| (chat.id.clone(), chat))
            .collect();
        for chat in &mut self.chats {
            if let Some(old) = previous.remove(&chat.id) {
                chat.loaded = old.loaded && self.current.as_ref() == Some(&chat.id);
                chat.typing = old.typing;
                chat.presence = old.presence;
                chat.messages = old.messages;
            }
        }
        self.index_chats();
        if self.contacts != contacts {
            self.contacts = contacts;
            self.contacts_revision = self.contacts_revision.wrapping_add(1);
        }
        let previous_current = self.current.clone();
        if let Some(id) = self.current.clone()
            && self.chat(&id).is_none()
            && let Some(chat) = previous.remove(&id)
        {
            self.chats.push(chat);
            self.index_chats();
        }
        if self.current.is_none() && first_chats {
            self.current = self.visible(Filter::All, "").first().cloned();
        }
        if self.current != previous_current {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        if let Some(id) = self.current.clone() {
            let was_loaded = self.chat(&id).is_some_and(|chat| chat.loaded);
            if history_chats.contains(&id) {
                self.load_older_page(id.clone(), true, cx);
            } else if was_loaded {
                self.refresh_thread(&id, cx);
            } else {
                self.load_thread(&id, cx);
            }
            self.mark_read(&id);
        }
        let current = self.current.clone();
        for id in history_chats.into_iter().filter(|id| current.as_ref() != Some(id)) {
            self.load_older_page(id, true, cx);
        }
        self.changed(cx);
    }
}

fn keep_transfer(message: &mut Message, shown: &Message) {
    if let (Some(attachment), Some(old)) = (message.attachment.as_mut(), shown.attachment.as_ref())
        && attachment.path.is_none()
    {
        attachment.transfer = old.transfer;
    }
}

fn settle_expired(db: &Connection, keep: bool) -> Result<Vec<(String, String)>, String> {
    let now = chrono::Local::now().timestamp();
    if keep {
        db::keep_expired(db, now).map_err(|error| error.to_string())?;
    }
    let gone = db::remove_expired(db, now).map_err(|error| error.to_string())?;
    let media = wa::media_dir();
    Ok(gone
        .into_iter()
        .map(|expired| {
            if let Some(file) = expired.file.as_deref().map(Path::new).filter(|file| file.starts_with(&media)) {
                std::fs::remove_file(file).ok();
            }
            (expired.chat, expired.wire_id)
        })
        .collect())
}

fn protect_cache() -> std::io::Result<()> {
    let key = crate::security::data_key()?;
    let media = wa::media_dir();
    crate::security::migrate_media_cache(&media.with_file_name("avatars"), &key)?;
    crate::security::migrate_media_cache(&media, &key)?;
    let former = std::env::temp_dir().join("kwebbol");
    if former.symlink_metadata().is_ok_and(|details| details.is_dir()) {
        std::fs::remove_dir_all(former.join("open")).ok();
    }
    let opened = crate::folders::opened_folder();
    if opened.exists() {
        std::fs::remove_dir_all(opened)?;
    }
    Ok(())
}

fn opened_prefix() -> String {
    format!("open-{}-", std::process::id())
}

/**
 * @name remove_opened_files
 * @description Removes the decrypted copies this process made for other apps.
 *
 * @example
 * remove_opened_files();
 */
pub fn remove_opened_files() {
    let Ok(entries) = std::fs::read_dir(crate::folders::opened_folder()) else {
        return;
    };
    let prefix = opened_prefix();
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix)
            && let Err(error) = std::fs::remove_file(entry.path())
        {
            log::error!("could not remove an opened file: {error}");
        }
    }
}

/**
 * @name open_path
 * @description Opens a downloaded file or a URL with the desktop's default application.
 *
 * @example
 * open_path("/home/me/.cache/kwebbol/media/scan.pdf")?;
 */
pub fn open_path(target: &str) -> Result<(), String> {
    if target.starts_with("https://") || target.starts_with("http://") {
        return crate::programs::open_externally(target);
    }
    let path = Path::new(target);
    if cfg!(not(target_os = "linux")) && crate::files::runs_code(path) {
        return Err("This file is a program, so Kwebbol does not start it. Save it first if you trust the sender.".to_string());
    }
    let unreadable = |error: std::io::Error| format!("Could not open this file: {error}");
    let key = crate::security::data_key().map_err(unreadable)?;
    let bytes = crate::security::read_media_file(path, &key).map_err(unreadable)?;
    let directory = crate::folders::opened_folder();
    crate::security::secure_media_directory(&directory).map_err(unreadable)?;
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|error| format!("Could not open this file: {error}"))?;
    let extension = path.extension().unwrap_or_default();
    let file = directory.join(format!(
        "{}{}.{}",
        opened_prefix(),
        random.iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
        extension.to_string_lossy()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(&file).map_err(unreadable)?;
    output.write_all(&bytes).map_err(unreadable)?;
    crate::programs::open_externally(&file)
}

fn quoted(chat: &Chat, reply: Option<MessageId>) -> (Option<QuoteTarget>, Option<Quote>) {
    let Some(message) = reply.and_then(|id| chat.messages.iter().find(|m| m.id == id)) else {
        return (None, None);
    };
    let Some(wire_id) = message.wire_id.as_ref() else {
        return (None, None);
    };
    let text = if message.text.is_empty() {
        message.media.summary().unwrap_or_default()
    } else {
        message.text.clone()
    };
    let target = QuoteTarget {
        wire_id: wire_id.to_string(),
        participant: if message.sender.is_me() {
            None
        } else {
            message.sender_jid.as_ref().map(|jid| jid.to_string())
        },
        text: text.to_string(),
    };
    let shown = Quote {
        target: message.wire_id.clone(),
        sender: message.sender.clone(),
        text,
    };
    (Some(target), Some(shown))
}

fn message_preview(message: &Message) -> Option<String> {
    if message.revoked {
        return Some("Message deleted".to_string());
    }
    let text = if message.text.is_empty() {
        message.media.summary().map(|summary| summary.to_string()).unwrap_or_default()
    } else {
        plain(&message.text)
    };
    (!text.trim().is_empty()).then_some(text)
}


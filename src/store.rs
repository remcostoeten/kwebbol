mod calls;
mod events;
mod threads;
mod sending;
mod transfers;
mod preferences;
mod linking;
use transfers::{keep_transfer, protect_cache, settle_expired};
pub use transfers::{open_path, remove_opened_files};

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

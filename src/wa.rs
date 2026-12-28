use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_channel::{Receiver, Sender as ChannelSender};
use rusqlite::Connection;
use gpui_kit::SharedString;
use whatsapp_rust::UploadOptions;
use whatsapp_rust::features::{MediaReuploadRequest, PollRef, PollVoteCiphertext, PresencePolicy};
use whatsapp_rust::pair_code::PairCodeOptions;
use whatsapp_rust::{MessageId as MessageId_, MessageSecret};
use whatsapp_rust::wacore::media_retry::MediaRetryResult;
use whatsapp_rust::download::{DownloadLimits, DownloadParams, MediaType};
use whatsapp_rust::prelude::*;
use whatsapp_rust::types::call::CallAction;
use whatsapp_rust::types::events::{LazyHistorySync, UnavailableType};
use whatsapp_rust::types::presence::{ChatActivity, PresenceStatus, ReceiptType};
use whatsapp_rust::waproto::whatsapp::message::extended_text_message::FontType;
use whatsapp_rust::{GroupParticipant, StatusPrivacySetting, StatusSendOptions};
use whatsapp_rust::{ProfilePictureRequest, ProfilePictureTarget, ProfilePictureType};
use whatsapp_rust::wacore_binary::JidExt;

mod marked;
mod chat_menu;
mod groups;
mod info;
mod profile;
mod receipts;
mod removal;
mod stickers;

pub use chat_menu::{MenuAnswer, MenuRequest};
pub use info::{InfoAnswer, InfoRequest, Membership};
pub use profile::{ProfileAnswer, ProfileRequest};
pub use removal::Removal;
pub use stickers::StickerRequest;

use crate::call::{CallUpdate, Calls};
use crate::cards::{card_message, selectable, shared_contact};
use crate::connection::{Failure, failure, link_code_problem};
use crate::db::{self, ChatPatch, MediaKeys, NameRank, StoredMessage};
use crate::marked::{PinChange, PinFor, note_pin, note_star, pins_in_history, read_pin, save_pin, set_star};
use crate::mentions::{show_names, user_of, wire_text};
use crate::mute::{is_muted, mute_end};
use crate::placeholder::needs_placeholder;
use crate::model::{
    Attachment, Delivery, FileInfo, LinkPreview, LiveLocation, Media, Member, Mention, Message, MessageId, PollInfo,
    PollOption, Quote, Sender, Transfer, VoiceNote, local_time, phone_label, thumbnail,
};

const RECONNECT_AFTER: Duration = Duration::from_secs(5);
const SOCKET_TIMEOUT: Duration = Duration::from_secs(30);
const AVATAR_TIMEOUT: Duration = Duration::from_secs(30);
const AVATAR_RETRY: Duration = Duration::from_secs(600);
const HISTORY_BATCH: usize = 2000;
const STATUS_BACKGROUND: u32 = 0xFFB8693A;
const UNNAMED: &str = "Kwebbol";

pub struct QuoteTarget {
    pub wire_id: String,
    pub participant: Option<String>,
    pub text: String,
}

#[derive(Clone)]
pub struct VideoPreview {
    pub width: u32,
    pub height: u32,
    pub frame: Vec<u8>,
}

struct SentFile {
    id: String,
    media: Media,
    keys: MediaKeys,
    video: Option<VideoPreview>,
}

pub struct ForwardFile {
    pub path: Option<String>,
    pub name: Option<String>,
    pub voice: Option<VoiceNote>,
}

pub enum Command {
    Forward {
        chat: String,
        from: String,
        wire_id: String,
        text: String,
        file: Option<ForwardFile>,
        local: MessageId,
    },
    Send {
        chat: String,
        text: String,
        local: MessageId,
        quote: Option<QuoteTarget>,
        mentions: Vec<Member>,
        link: Option<LinkPreview>,
    },
    FetchMembers {
        chat: String,
    },
    Recipients {
        chat: String,
        wire_id: String,
    },
    Edit {
        chat: String,
        wire_id: String,
        text: String,
    },
    Revoke {
        chat: String,
        wire_id: String,
    },
    Typing {
        chat: String,
        typing: bool,
    },
    Watch {
        chat: String,
    },
    FetchOlder {
        chat: String,
    },
    Archive {
        chat: String,
        archived: bool,
    },
    FetchAvatars,
    Logout,
    SendFile {
        chat: String,
        path: String,
        voice: Option<VoiceNote>,
        caption: String,
        quote: Option<QuoteTarget>,
        local: MessageId,
    },
    Download {
        chat: String,
        wire_id: String,
        name: Option<String>,
    },
    MarkRead {
        chat: String,
        items: Vec<(String, Option<String>)>,
    },
    MarkUnread {
        chat: String,
    },
    RetryReads,
    LinkWithPhone {
        number: String,
    },
    CancelPhoneLink,
    Presence {
        hidden: bool,
    },
    Pin {
        chat: String,
        pinned: bool,
    },
    React {
        chat: String,
        wire_id: String,
        emoji: String,
    },
    Vote {
        chat: String,
        poll_id: String,
        options: Vec<String>,
    },
    Mute {
        chat: String,
        muted: bool,
        until: Option<i64>,
    },
    StartCall {
        chat: String,
        microphone: String,
    },
    AcceptCall {
        call_id: String,
        microphone: String,
    },
    RejectCall {
        call_id: String,
    },
    EndCall,
    SetCallMuted(bool),
    SendStatus {
        text: String,
        recipients: Vec<String>,
    },
    Star {
        chat: String,
        wire_id: String,
        starred: bool,
    },
    PinMessage {
        chat: String,
        wire_id: String,
        pinned_for: Option<PinFor>,
    },
    ChatMenu(MenuRequest),
    Info(InfoRequest),
    Sticker(StickerRequest),
    Profile(ProfileRequest),
    Remove(Removal),
    SaveContact {
        jid: String,
        name: String,
    },
    SendCard {
        chat: String,
        media: Media,
        local: MessageId,
    },
}

pub enum Inbound {
    Qr(String),
    LinkCode {
        code: String,
        valid_for: Duration,
    },
    LinkCodeFailed(String),
    Linked,
    Connecting,
    Online,
    LoggedOut,
    Syncing(Option<u32>),
    Synced,
    Messages(Vec<StoredMessage>),
    FileSent {
        chat: String,
        local: MessageId,
        media: Media,
        video: Option<VideoPreview>,
    },
    SendResult {
        chat: String,
        local: MessageId,
        wire_id: Option<String>,
        sent_at: i64,
    },
    Receipt {
        chat: String,
        ids: Vec<String>,
        delivery: Delivery,
    },
    Recipients {
        chat: String,
        wire_id: String,
        failed: bool,
    },
    Typing {
        chat: String,
        typing: bool,
    },
    Me(String),
    Changed(Vec<Change>),
    Thread(String),
    Presence {
        chat: String,
        text: Option<String>,
    },
    Avatar {
        chat: String,
        path: Option<String>,
    },
    Members {
        chat: String,
        members: Vec<Member>,
    },
    MembersChanged(String),
    Downloaded {
        chat: String,
        wire_id: String,
        path: Option<String>,
    },
    Removed {
        chat: String,
        wire_ids: Vec<String>,
        gone: bool,
    },
    Restore(String),
    Reload,
    History,
    Error(String),
    Stopped(String),
    Trouble(String),
    Call(CallUpdate),
    StatusPosted(Result<usize, String>),
    ChatMenu(MenuAnswer),
    Info(InfoAnswer),
    Stickers,
    Profile(ProfileAnswer),
}

#[derive(Clone)]
pub struct Bridge {
    commands: ChannelSender<Command>,
}

impl Bridge {
    pub fn send(&self, command: Command) {
        if let Err(error) = self.commands.try_send(command) {
            log::error!("could not hand a command to WhatsApp: {error}");
        }
    }
}

/**
 * @name command_channel
 * @description Creates a command sender and the receiver used to start the WhatsApp worker.
 *
 * @example
 * let (bridge, commands) = command_channel();
 */
pub fn command_channel() -> (Bridge, Receiver<Command>) {
    let (commands, command_rx) = async_channel::unbounded();
    (Bridge { commands }, command_rx)
}

struct State {
    db: Connection,
    aliases: HashMap<String, String>,
    named_groups: std::collections::HashSet<String>,
    me: String,
    erased: u64,
    meanwhile: Meanwhile,
}

#[derive(Default)]
struct Meanwhile {
    imports: usize,
    unread: HashMap<String, Unread>,
    redo: Vec<Box<dyn Fn(&Connection) + Send>>,
    votes: Vec<PendingVote>,
}

#[derive(Default)]
struct Unread {
    replaces_history: bool,
    count: u32,
}

impl State {
    // History that is still being imported holds older values, so a live change is applied again after it.
    fn change<T: 'static>(&mut self, change: impl Fn(&Connection) -> T + Send + 'static) -> T {
        let done = change(&self.db);
        if self.meanwhile.imports > 0 {
            self.meanwhile.redo.push(Box::new(move |db: &Connection| {
                change(db);
            }));
        }
        done
    }

    fn count_unread(&mut self, chat: &str) -> rusqlite::Result<()> {
        if self.meanwhile.imports > 0 {
            self.meanwhile.unread.entry(chat.to_string()).or_default().count += 1;
        }
        db::add_unread(&self.db, chat, 1)
    }

    fn marked(&mut self, chat: &str, count: u32) {
        if self.meanwhile.imports > 0 {
            let unread = Unread { replaces_history: true, count };
            self.meanwhile.unread.insert(chat.to_string(), unread);
        }
    }

    fn unread_after_history(&self, chat: &str, earlier: Option<u32>) -> Option<u32> {
        match self.meanwhile.unread.get(chat) {
            Some(unread) if unread.replaces_history => Some(unread.count),
            Some(unread) => earlier.map(|earlier| earlier.saturating_add(unread.count)),
            None => earlier,
        }
    }

    fn expect_history(&mut self) -> u64 {
        self.meanwhile.imports += 1;
        self.erased
    }

    fn history_written(&mut self, erased: u64) -> Vec<PendingVote> {
        if erased != self.erased {
            return Vec::new();
        }
        for change in &self.meanwhile.redo {
            change(&self.db);
        }
        let votes = std::mem::take(&mut self.meanwhile.votes);
        self.meanwhile.imports -= 1;
        if self.meanwhile.imports == 0 {
            self.meanwhile = Meanwhile::default();
        }
        votes
    }

    fn erase(&mut self) -> rusqlite::Result<()> {
        self.erased += 1;
        self.meanwhile = Meanwhile::default();
        db::clear_account(&self.db)
    }
}

struct Database {
    state: tokio::sync::Mutex<State>,
    importing: tokio::sync::Mutex<()>,
}

impl Database {
    fn with<T>(&self, work: impl FnOnce(&mut State) -> T) -> T {
        tokio::task::block_in_place(|| {
            let mut state = self.state.blocking_lock();
            // A panic in a history import leaves its transaction open.
            db::end_batch(&state.db).ok();
            work(&mut *state)
        })
    }

    fn history_part(&self, erased: u64, work: impl FnOnce(&mut State)) -> Option<rusqlite::Result<()>> {
        self.with(|state| {
            (state.erased == erased).then(|| {
                db::begin_batch(&state.db).ok();
                work(&mut *state);
                db::end_batch(&state.db)
            })
        })
    }
}

type Shared = Arc<Database>;

/**
 * @name start
 * @description Starts the WhatsApp connection on its own thread and returns the handle the UI sends commands through.
 *
 * @example
 * let (inbound_tx, inbound_rx) = async_channel::unbounded();
 * let (bridge, commands) = command_channel();
 * start(inbound_tx, commands);
 */
pub fn start(inbound: ChannelSender<Inbound>, command_rx: Receiver<Command>) {
    let spare = inbound.clone();
    let spawned = std::thread::Builder::new()
        .name("whatsapp".into())
        .spawn(move || {
            let reason = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(run(inbound.clone(), command_rx)),
                Err(error) => not_started("Could not start the connection to WhatsApp", error),
            };
            report_stop(&inbound, reason);
        });
    if let Err(error) = spawned {
        report_stop(&spare, not_started("Could not start the connection to WhatsApp", error));
    }
}

fn not_started(problem: &str, error: impl std::fmt::Display) -> String {
    format!("{problem}: {error}. Nothing is sent or received until this is fixed.")
}

fn report_stop(inbound: &ChannelSender<Inbound>, reason: String) {
    log::error!("{reason}");
    inbound.try_send(Inbound::Stopped(reason)).ok();
}

enum SessionEnd {
    LoggedOut,
    Retry,
    Stopped(String),
}

#[derive(Default)]
struct StopWatch(Mutex<Option<String>>);

impl EventHandler for StopWatch {
    fn handle_event(&self, event: Arc<Event>) {
        if let Some(Failure::Stops(message)) = failure(&event)
            && let Ok(mut reason) = self.0.lock()
        {
            reason.get_or_insert(message);
        }
    }
}

async fn run(inbound: ChannelSender<Inbound>, commands: Receiver<Command>) -> String {
    let dir = db::data_dir();
    let db_key = match crate::security::data_key() {
        Ok(key) => key,
        Err(error) => return not_started("Could not access the system keyring", error),
    };
    let db = match db::open_secure(&dir.join("messages.db"), &db_key) {
        Ok(db) => db,
        Err(error) => return not_started("Could not open the message database", error),
    };
    let aliases = db::load_aliases(&db).unwrap_or_default().into_iter().collect();
    let me = db::meta(&db, "me_jid").unwrap_or_default();
    let state: Shared = Arc::new(Database {
        state: tokio::sync::Mutex::new(State {
            db,
            aliases,
            named_groups: Default::default(),
            me,
            erased: 0,
            meanwhile: Meanwhile::default(),
        }),
        importing: tokio::sync::Mutex::new(()),
    });

    loop {
        inbound.send(Inbound::Connecting).await.ok();
        match session(&dir, state.clone(), inbound.clone(), commands.clone()).await {
            SessionEnd::LoggedOut => remove_session(&dir),
            SessionEnd::Retry => tokio::time::sleep(RECONNECT_AFTER).await,
            SessionEnd::Stopped(reason) => return reason,
        }
    }
}

fn remove_session(dir: &std::path::Path) {
    for suffix in ["", "-wal", "-shm"] {
        std::fs::remove_file(dir.join(format!("session.db{suffix}"))).ok();
    }
}

async fn session(
    dir: &std::path::Path,
    state: Shared,
    inbound: ChannelSender<Inbound>,
    commands: Receiver<Command>,
) -> SessionEnd {
    let path = dir.join("session.db");
    let session_key = match crate::security::data_key() {
        Ok(key) => key,
        Err(error) => {
            inbound.send(Inbound::Error(format!("Could not access the system keyring: {error}"))).await.ok();
            return SessionEnd::Retry;
        }
    };
    if let Err(error) = crate::security::protect_database(&path, &session_key) {
        inbound.send(Inbound::Error(format!("Could not encrypt the WhatsApp session: {error}"))).await.ok();
        return SessionEnd::Retry;
    }
    let sql_key = crate::security::sqlcipher_key(&session_key);
    let config = whatsapp_rust::store::SqliteDatabaseConfig::default().with_connection_init(move |connection| {
        use diesel::connection::SimpleConnection;
        connection.batch_execute(&format!("PRAGMA key = \"{sql_key}\"; SELECT count(*) FROM sqlite_master;"))?;
        Ok(())
    });
    let database = match whatsapp_rust::store::SqliteDatabase::open(path.to_string_lossy().as_ref(), config).await {
        Ok(store) => store,
        Err(error) => {
            log::error!("could not open the session store: {error}");
            inbound.send(Inbound::Error(format!("Could not open the WhatsApp session: {error}"))).await.ok();
            return SessionEnd::Retry;
        }
    };
    let store = database.store(1);
    let logged_out = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let handler_state = state.clone();
    let handler_inbound = inbound.clone();
    let handler_logged_out = logged_out.clone();
    let calls: Arc<std::sync::OnceLock<Calls>> = Arc::default();
    let handler_calls = calls.clone();
    // The builder replaces the stored name on every start, so it gets your own name back.
    let my_name = state.with(|state| db::meta(&state.db, "my_name"));
    let bot = Bot::builder()
        .with_backend(store)
        .with_push_name(my_name.unwrap_or_else(|| UNNAMED.to_string()))
        .on_event(move |event, client| {
            let state = handler_state.clone();
            let inbound = handler_inbound.clone();
            let logged_out = handler_logged_out.clone();
            let calls = handler_calls
                .get_or_init(|| Calls::new(client.clone(), inbound.clone()))
                .clone();
            async move {
                handle(event, client, state, inbound, logged_out, calls).await;
            }
        })
        .build()
        .await;
    let bot = match bot {
        Ok(bot) => bot,
        Err(error) => {
            log::error!("could not start WhatsApp: {error}");
            inbound.send(Inbound::Error(format!("Could not start WhatsApp: {error}"))).await.ok();
            return SessionEnd::Retry;
        }
    };
    let client = bot.client();
    let stop_watch = Arc::new(StopWatch::default());
    let _watching = client.subscribe_handler(stop_watch.clone());
    if crate::plus::current().hide_online {
        client.set_presence_policy(PresencePolicy::Manual);
    }
    let calls = calls.get_or_init(|| Calls::new(client.clone(), inbound.clone())).clone();
    let handle = bot.spawn();
    let worker = tokio::spawn(serve_commands(client, commands, state, inbound, logged_out.clone(), calls.clone()));
    handle.await;
    worker.abort();
    calls.hang_up();
    if logged_out.load(std::sync::atomic::Ordering::SeqCst) {
        return SessionEnd::LoggedOut;
    }
    match stop_watch.0.lock().ok().and_then(|mut reason| reason.take()) {
        Some(reason) => SessionEnd::Stopped(reason),
        None => SessionEnd::Retry,
    }
}

async fn serve_commands(
    client: Arc<Client>,
    commands: Receiver<Command>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
    logged_out: Arc<std::sync::atomic::AtomicBool>,
    calls: Calls,
) {
    let downloads = Arc::new(tokio::sync::Semaphore::new(3));
    let mut avatars = tokio::task::JoinSet::new();
    let mut linking = tokio::task::JoinSet::new();
    while let Ok(command) = commands.recv().await {
        match command {
            Command::Send { chat, text, local, quote, mentions, link } => {
                let sent_at = chrono::Local::now().timestamp();
                let me = state.with(|state| state.me.clone());
                let local_quote = quote.as_ref().map(|quote| stored_quote(&state, quote, &me));
                let (wire, mentioned) = wire_text(&text, &mentions);
                let mut outgoing_message = reply_message(&wire, quote.as_ref(), &me, mentioned.clone());
                if let Some(link) = &link {
                    add_link_preview(&mut outgoing_message, &wire, link);
                }
                with_chat_timer(&state, &chat, &mut outgoing_message);
                let result = match chat.parse::<Jid>() {
                    Ok(jid) => client
                        .send_message(jid, outgoing_message)
                        .await
                        .map_err(|error| log::error!("send failed: {error}"))
                        .ok(),
                    Err(_) => None,
                };
                let wire_id = result.map(|sent| sent.message_id.to_string());
                if let Some(id) = &wire_id {
                    let mut message = outgoing(id, sent_at, text.into(), Media::None, None);
                    message.quote = local_quote;
                    message.link = link;
                    message.mentions = mentions
                        .iter()
                        .filter(|member| mentioned.contains(&member.jid.to_string()))
                        .map(|member| Mention {
                            name: member.name.clone(),
                            me: false,
                        })
                        .collect();
                    if let Err(error) = record_sent(&state, &chat, message, None, None, sent_at) {
                        inbound.send(Inbound::Error(format!("Message sent but could not be saved locally: {error}"))).await.ok();
                    }
                }
                inbound
                    .send(Inbound::SendResult { chat, local, wire_id, sent_at })
                    .await
                    .ok();
            }
            Command::SendFile { chat, path, voice, caption, quote, local } => {
                let me = state.with(|state| state.me.clone());
                let context = quote.as_ref().map(|quote| quote_context(quote, &me));
                let stored = quote.as_ref().map(|quote| stored_quote(&state, quote, &me));
                let outgoing_file =
                    OutgoingFile { path, name: None, voice, as_document: false, caption, context, quote: stored };
                deliver_file(&client, &state, &inbound, chat, outgoing_file, local).await;
            }
            Command::Forward { chat, from, wire_id, text, file, local } => {
                let Some(file) = file else {
                    let sent_at = chrono::Local::now().timestamp();
                    let mut extended = wa::message::ExtendedTextMessage::default();
                    extended.text = Some(text.clone());
                    extended.context_info = MessageField::some(forwarded_context());
                    let mut message = wa::Message::default();
                    message.extended_text_message = MessageField::some(extended);
                    with_chat_timer(&state, &chat, &mut message);
                    let result = match chat.parse::<Jid>() {
                        Ok(jid) => client
                            .send_message(jid, message)
                            .await
                            .map_err(|error| log::error!("forward failed: {error}"))
                            .ok(),
                        Err(_) => None,
                    };
                    let sent = result.map(|sent| sent.message_id.to_string());
                    if let Some(id) = &sent {
                        let message = outgoing(id, sent_at, text.into(), Media::None, None);
                        if let Err(error) = record_sent(&state, &chat, message, None, None, sent_at) {
                            inbound.send(Inbound::Error(format!("Message sent but could not be saved locally: {error}"))).await.ok();
                        }
                    }
                    inbound
                        .send(Inbound::SendResult { chat, local, wire_id: sent, sent_at })
                        .await
                        .ok();
                    continue;
                };
                let as_document = state
                    .with(|state| db::media_keys(&state.db, &from, &wire_id))
                    .is_some_and(|keys| keys.kind == "document");
                let path = match file.path {
                    Some(path) => Some(path),
                    None => {
                        let path = download(&client, &state, &from, &wire_id, file.name.as_deref()).await;
                        inbound
                            .send(Inbound::Downloaded { chat: from, wire_id, path: path.clone() })
                            .await
                            .ok();
                        path
                    }
                };
                let Some(path) = path else {
                    let sent_at = chrono::Local::now().timestamp();
                    inbound
                        .send(Inbound::SendResult { chat, local, wire_id: None, sent_at })
                        .await
                        .ok();
                    continue;
                };
                let outgoing_file = OutgoingFile {
                    path: path.clone(),
                    name: file.name,
                    voice: file.voice,
                    as_document,
                    caption: text,
                    context: Some(forwarded_context()),
                    quote: None,
                };
                if let Some(id) = deliver_file(&client, &state, &inbound, chat.clone(), outgoing_file, local).await {
                    inbound
                        .send(Inbound::Downloaded { chat, wire_id: id, path: Some(path) })
                        .await
                        .ok();
                }
            }
            Command::Download { chat, wire_id, name } => {
                let client = client.clone();
                let state = state.clone();
                let inbound = inbound.clone();
                let downloads = downloads.clone();
                tokio::spawn(async move {
                    let _permit = downloads.acquire().await.ok();
                    let path = download(&client, &state, &chat, &wire_id, name.as_deref()).await;
                    inbound
                        .send(Inbound::Downloaded { chat, wire_id, path })
                        .await
                        .ok();
                });
            }
            Command::MarkRead { chat, items } => {
                let Ok(jid) = chat.parse::<Jid>() else {
                    continue;
                };
                let mut by_sender: HashMap<Option<String>, Vec<String>> = HashMap::new();
                for (id, sender) in items {
                    by_sender.entry(sender).or_default().push(id);
                }
                for (sender, ids) in by_sender {
                    if !send_read_receipts(&client, &jid, sender.as_deref(), &ids).await {
                        let kept = store_locally(&state, |db| {
                            db::keep_unsent_receipts(db, &chat, sender.as_deref(), &ids)
                        });
                        if let Err(error) = kept {
                            log::error!("could not keep read receipts for later: {error}");
                        }
                    }
                }
                mark_chat(&client, &state, &chat, true).await;
            }
            Command::Pin { chat, pinned } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let actions = client.chat_actions();
                    let done = if pinned {
                        actions.pin_chat(&jid).await
                    } else {
                        actions.unpin_chat(&jid).await
                    };
                    if let Err(error) = done {
                        report(&inbound, format!("Could not change the pin on your other devices: {error}")).await;
                    }
                }
            }
            Command::Mute { chat, muted, until } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let actions = client.chat_actions();
                    let done = match until {
                        Some(end) if muted => actions.mute_chat_until(&jid, end * 1_000).await,
                        _ if muted => actions.mute_chat(&jid).await,
                        _ => actions.unmute_chat(&jid).await,
                    };
                    if let Err(error) = done {
                        report(&inbound, format!("Could not change mute on your other devices: {error}")).await;
                    }
                }
            }
            Command::React { chat, wire_id, emoji } => {
                if let Err(error) = react(&client, &state, &chat, &wire_id, &emoji).await {
                    report(&inbound, format!("Could not send your reaction: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Vote { chat, poll_id, options } => {
                if let Err(error) = vote(&client, &state, &chat, &poll_id, &options).await {
                    report(&inbound, format!("Could not send your vote: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Edit { chat, wire_id, text } => {
                let Ok(jid) = chat.parse::<Jid>() else {
                    continue;
                };
                let edited = match target_ref(&jid, &wire_id, None, true) {
                    Some(target) => client
                        .edit_message(EditRequest::new(target, wa::Message::text(text.clone())))
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    None => Err("this message cannot be edited".to_string()),
                };
                match edited {
                    Ok(()) => {
                        let at = chat.clone();
                        if let Err(error) = state.with(|state| state.change(move |db| db::apply_edit(db, &at, &wire_id, &text))) {
                            report(&inbound, format!("Message was edited but the local copy could not be updated: {error}")).await;
                        }
                    }
                    Err(error) => report(&inbound, format!("Could not edit the message: {error}")).await,
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Revoke { chat, wire_id } => {
                let Ok(jid) = chat.parse::<Jid>() else {
                    continue;
                };
                let revoked = match target_ref(&jid, &wire_id, None, true) {
                    Some(target) => client
                        .revoke_message(&target)
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    None => Err("this message cannot be deleted".to_string()),
                };
                match revoked {
                    Ok(()) => {
                        let at = chat.clone();
                        if let Err(error) = state.with(|state| state.change(move |db| db::apply_revoke(db, &at, &wire_id, false))) {
                            report(&inbound, format!("Message was deleted but the local copy could not be updated: {error}")).await;
                        }
                    }
                    Err(error) => report(&inbound, format!("Could not delete the message: {error}")).await,
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Typing { chat, typing } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let chatstate = client.chatstate();
                    if typing {
                        chatstate.send_composing(&jid).await.ok();
                    } else {
                        chatstate.send_paused(&jid).await.ok();
                    }
                }
            }
            Command::Watch { chat } => {
                if let Ok(jid) = chat.parse::<Jid>()
                    && !jid.is_group()
                {
                    client.presence().subscribe(jid).await.ok();
                }
            }
            Command::FetchOlder { chat } => {
                let oldest = state.with(|state| db::oldest_message(&state.db, &chat));
                if let (Ok(jid), Some((id, from_me, ts))) = (chat.parse::<Jid>(), oldest) {
                    client
                        .fetch_message_history(&jid, &id, from_me, ts * 1000, 50)
                        .await
                        .map_err(|error| log::error!("could not ask the phone for older messages: {error}"))
                        .ok();
                }
            }
            Command::Archive { chat, archived } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let actions = client.chat_actions();
                    let done = if archived {
                        actions.archive_chat(&jid, None).await
                    } else {
                        actions.unarchive_chat(&jid, None).await
                    };
                    if let Err(error) = done {
                        report(&inbound, format!("Could not change the archive on your other devices: {error}")).await;
                    }
                }
                if let Err(error) = state.with(|state| state.change(move |db| db::set_archived(db, &chat, archived))) {
                    report(&inbound, format!("Could not save the archive change: {error}")).await;
                }
            }
            Command::FetchMembers { chat } => {
                let client = client.clone();
                let state = state.clone();
                let inbound = inbound.clone();
                tokio::spawn(async move {
                    if let Some(members) = fetch_members(&client, &state, &chat).await {
                        inbound.send(Inbound::Members { chat, members }).await.ok();
                    }
                });
            }
            Command::Recipients { chat, wire_id } => {
                receipts::gather(chat, wire_id, &client, &state, &inbound);
            }
            Command::FetchAvatars => {
                let client = client.clone();
                let state = state.clone();
                let inbound = inbound.clone();
                avatars.abort_all();
                avatars.spawn(async move { fetch_avatars(&client, &state, &inbound).await });
            }
            Command::Logout => {
                logged_out.store(true, std::sync::atomic::Ordering::SeqCst);
                let outcome = client.logout().await;
                log::warn!("unlinked: {outcome:?}");
                if let Err(error) = state.with(State::erase) {
                    report(&inbound, format!("Could not remove your local messages: {error}")).await;
                }
                inbound.send(Inbound::LoggedOut).await.ok();
            }
            Command::Presence { hidden } => {
                if hidden {
                    client.set_presence_policy(PresencePolicy::Manual);
                } else {
                    client.set_presence_policy(PresencePolicy::Automatic);
                }
                announce_presence(&client, hidden).await;
            }
            Command::MarkUnread { chat } => mark_chat(&client, &state, &chat, false).await,
            Command::RetryReads => retry_reads(&client, &state).await,
            Command::LinkWithPhone { number } => {
                linking.abort_all();
                linking.spawn(request_link_code(client.clone(), number, inbound.clone()));
            }
            Command::CancelPhoneLink => {
                linking.abort_all();
                client.cancel_pair_code().await;
                client.reconnect_immediately().await;
            }
            Command::StartCall { chat, microphone } => calls.dial(chat, microphone),
            Command::AcceptCall { call_id, microphone } => calls.accept(&call_id, microphone),
            Command::RejectCall { call_id } => calls.reject(&call_id),
            Command::EndCall => calls.hang_up(),
            Command::SetCallMuted(muted) => calls.set_muted(muted),
            Command::SendStatus { text, recipients } => {
                let posted = post_status(&client, &text, &recipients).await;
                inbound.send(Inbound::StatusPosted(posted)).await.ok();
            }
            Command::Star { chat, wire_id, starred } => {
                if let Err(error) = marked::star(&client, &state, &chat, &wire_id, starred).await {
                    report(&inbound, format!("Could not change the star: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::PinMessage { chat, wire_id, pinned_for } => {
                if let Err(error) = marked::pin(&client, &state, &chat, &wire_id, pinned_for).await {
                    report(&inbound, format!("Could not change the pinned message: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::ChatMenu(request) => chat_menu::run(request, &client, &state, &inbound).await,
            Command::Info(request) => info::run(request, &client, &state, &inbound).await,
            Command::Sticker(request) => stickers::run(request, &client, &state, &inbound).await,
            Command::Profile(request) => profile::run(request, &client, &state, &inbound),
            Command::Remove(removal) => removal::run(removal, &client, &state, &inbound).await,
            Command::SaveContact { jid, name } => {
                if let Err(error) = save_contact(&client, &state, &jid, &name).await {
                    report(&inbound, format!("Could not save the contact: {error}")).await;
                }
                inbound.send(Inbound::Reload).await.ok();
            }
            Command::SendCard { chat, media, local } => {
                let sent_at = chrono::Local::now().timestamp();
                let wire_id = send_card(&client, &state, &inbound, &chat, media, sent_at).await;
                inbound
                    .send(Inbound::SendResult { chat, local, wire_id, sent_at })
                    .await
                    .ok();
            }
        }
    }
}

async fn send_read_receipts(client: &Arc<Client>, chat: &Jid, sender: Option<&str>, ids: &[String]) -> bool {
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    if crate::plus::current().hide_read {
        return chat.is_group() || mark_read_quietly(client, chat, &refs).await;
    }
    let sender = sender.and_then(|sender| sender.parse::<Jid>().ok());
    client
        .mark_as_read(chat, sender.as_ref(), &refs)
        .await
        .map_err(|error| log::error!("could not send read receipts: {error}"))
        .is_ok()
}

async fn mark_chat(client: &Arc<Client>, state: &Shared, chat: &str, read: bool) {
    let Ok(jid) = chat.parse::<Jid>() else {
        return;
    };
    let sent = client.chat_actions().mark_chat_as_read(&jid, read, None).await;
    if let Err(error) = &sent {
        log::error!("could not mark a chat on your other devices: {error}");
    }
    let kept = store_locally(state, |db| match &sent {
        Ok(_) => db::drop_unsent_mark(db, chat),
        Err(_) => db::keep_unsent_mark(db, chat, read),
    });
    if let Err(error) = kept {
        log::error!("could not keep a read change for later: {error}");
    }
    state.with(|state| state.marked(chat, u32::from(!read)));
}

async fn retry_reads(client: &Arc<Client>, state: &Shared) {
    let (receipts, marks) = state.with(|state| {
        let receipts = db::unsent_receipts(&state.db).unwrap_or_default();
        (receipts, db::unsent_marks(&state.db).unwrap_or_default())
    });
    for unsent in receipts {
        let Ok(jid) = unsent.chat.parse::<Jid>() else {
            continue;
        };
        if send_read_receipts(client, &jid, unsent.sender.as_deref(), &unsent.ids).await {
            let dropped = store_locally(state, |db| db::drop_unsent_receipts(db, &unsent.chat, &unsent.ids));
            if let Err(error) = dropped {
                log::error!("could not forget sent read receipts: {error}");
            }
        }
    }
    for (chat, read) in marks {
        mark_chat(client, state, &chat, read).await;
    }
}

async fn announce_presence(client: &Arc<Client>, hidden: bool) {
    let presence = client.presence();
    let sent = if hidden {
        presence.set_unavailable().await
    } else {
        presence.set_available().await
    };
    if let Err(error) = sent {
        log::error!("could not set your online status, it is set again after a reconnect: {error}");
    }
}

async fn request_link_code(client: Arc<Client>, number: String, inbound: ChannelSender<Inbound>) {
    if let Err(error) = client.wait_for_socket_ready(SOCKET_TIMEOUT).await {
        log::error!("could not get a linking code: {error}");
        inbound.send(Inbound::LinkCodeFailed(link_code_problem(None).to_string())).await.ok();
        return;
    }
    // A code that is still valid would make the new request fail.
    client.cancel_pair_code().await;
    let options = PairCodeOptions {
        phone_number: number,
        ..Default::default()
    };
    // Both the code and a failure arrive as events.
    client.pair_with_code(options).await.ok();
}

async fn report(inbound: &ChannelSender<Inbound>, message: String) {
    log::error!("{message}");
    inbound.send(Inbound::Error(message)).await.ok();
}

fn store_locally(state: &Shared, change: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> Result<(), String> {
    state.with(|state| change(&state.db)).map_err(|error| error.to_string())
}

async fn save_contact(client: &Arc<Client>, state: &Shared, jid: &str, name: &str) -> Result<(), String> {
    let id = jid.parse::<Jid>().map_err(|error| error.to_string())?;
    let first = name.split_whitespace().next().map(str::to_string);
    client
        .chat_actions()
        .save_contact(&id, Some(name.to_string()), first, true)
        .await
        .map_err(|error| error.to_string())?;
    store_locally(state, |db| db::save_contact_name(db, jid, name))
}

async fn post_status(client: &Arc<Client>, text: &str, recipients: &[String]) -> Result<usize, String> {
    let people: Vec<Jid> = recipients.iter().filter_map(|jid| jid.parse().ok()).collect();
    if people.is_empty() {
        return Err("choose at least one person".to_string());
    }
    if !client.is_logged_in() {
        return Err("Kwebbol is not connected to WhatsApp, try again in a moment".to_string());
    }
    client
        .status()
        .send_text(
            text,
            STATUS_BACKGROUND,
            FontType::SYSTEM,
            &people,
            StatusSendOptions::default().with_privacy(StatusPrivacySetting::AllowList),
        )
        .await
        .map(|_| people.len())
        .map_err(|error| error.to_string())
}

struct OutgoingFile {
    path: String,
    name: Option<String>,
    voice: Option<VoiceNote>,
    as_document: bool,
    caption: String,
    context: Option<wa::ContextInfo>,
    quote: Option<Quote>,
}

async fn deliver_file(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    chat: String,
    file: OutgoingFile,
    local: MessageId,
) -> Option<String> {
    let OutgoingFile { path, name, voice, as_document, caption, context, quote } = file;
    let sent_at = chrono::Local::now().timestamp();
    let sent = send_file(client, state, &chat, &path, name.as_deref(), voice, as_document, &caption, context).await;
    let wire_id = sent.as_ref().map(|file| file.id.clone());
    if let Some(SentFile { id, media, keys, video }) = sent {
        let attachment = Attachment {
            width: video.as_ref().map_or(0, |video| video.width),
            height: video.as_ref().map_or(0, |video| video.height),
            thumb: None,
            path: Some(path.clone().into()),
            transfer: Transfer::Idle,
        };
        let mut message = outgoing(&id, sent_at, caption.into(), media.clone(), Some(attachment));
        message.quote = quote;
        let thumb = video.as_ref().map(|video| video.frame.clone());
        if let Err(error) = record_sent(state, &chat, message, Some(keys), thumb, sent_at) {
            inbound.send(Inbound::Error(format!("File sent but could not be saved locally: {error}"))).await.ok();
        }
        inbound
            .send(Inbound::FileSent {
                chat: chat.clone(),
                local,
                media,
                video,
            })
            .await
            .ok();
    }
    inbound
        .send(Inbound::SendResult { chat, local, wire_id: wire_id.clone(), sent_at })
        .await
        .ok();
    wire_id
}

fn forwarded_context() -> wa::ContextInfo {
    let mut context = wa::ContextInfo::default();
    context.is_forwarded = Some(true);
    context.forwarding_score = Some(1);
    context
}

fn reply_message(text: &str, quote: Option<&QuoteTarget>, me: &str, mentioned: Vec<String>) -> wa::Message {
    if quote.is_none() && mentioned.is_empty() {
        return wa::Message::text(text.to_string());
    }
    let mut context = quote.map(|quote| quote_context(quote, me)).unwrap_or_default();
    context.mentioned_jid = mentioned;
    let mut extended = wa::message::ExtendedTextMessage::default();
    extended.text = Some(text.to_string());
    extended.context_info = MessageField::some(context);
    let mut message = wa::Message::default();
    message.extended_text_message = MessageField::some(extended);
    message
}

fn quote_context(quote: &QuoteTarget, me: &str) -> wa::ContextInfo {
    let mut context = wa::ContextInfo::default();
    context.stanza_id = Some(quote.wire_id.clone());
    context.participant = Some(quote.participant.clone().unwrap_or_else(|| me.to_string()));
    context.quoted_message = MessageField::some(wa::Message::text(quote.text.clone()));
    context
}

fn stored_quote(state: &Shared, quote: &QuoteTarget, me: &str) -> Quote {
    let mine = quote.participant.as_deref().is_none_or(|participant| participant == me);
    Quote {
        target: Some(quote.wire_id.clone().into()),
        sender: if mine {
            Sender::Me
        } else {
            state.with(|state| quote_sender(state, quote.participant.as_deref()))
        },
        text: quote.text.clone().into(),
    }
}

async fn fetch_members(client: &Arc<Client>, state: &Shared, chat: &str) -> Option<Vec<Member>> {
    let jid = chat.parse::<Jid>().ok()?;
    let meta = client
        .groups()
        .fetch_metadata(&jid)
        .await
        .map_err(|error| log::error!("could not load the group members: {error}"))
        .ok()?;
    let mut members: Vec<Member> = state.with(|state| {
        meta.participants
            .iter()
            .filter_map(|participant| {
                let (address, name) = participant_identity(state, participant);
                if address == state.me {
                    return None;
                }
                Some(Member {
                    jid: participant.jid.to_non_ad().to_string().into(),
                    name: name.into(),
                })
            })
            .collect::<Vec<_>>()
    });
    members.sort_by_key(|member| member.name.to_lowercase());
    Some(members)
}

fn participant_identity(state: &State, participant: &GroupParticipant) -> (String, String) {
    let address = participant
        .phone_number
        .as_ref()
        .map(|phone| phone.to_non_ad().to_string())
        .unwrap_or_else(|| normalize(&state.aliases, &participant.jid));
    let saved: Option<String> = state
        .db
        .query_row("SELECT name FROM names WHERE jid = ?1", [&address], |row| row.get(0))
        .ok();
    let name = saved
        .or_else(|| {
            participant
                .details
                .as_ref()
                .and_then(|details| details.display_name.as_ref().map(|name| name.to_string()))
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| phone_label(&address));
    (address, name)
}

fn resolve_mentions(state: &State, text: String, jids: &[String]) -> (String, Vec<Mention>) {
    if jids.is_empty() {
        return (text, Vec::new());
    }
    let mut people = Vec::new();
    let mut mentions = Vec::new();
    for raw in jids {
        let address = raw
            .parse::<Jid>()
            .map(|jid| normalize(&state.aliases, &jid))
            .unwrap_or_else(|_| raw.clone());
        let me = !state.me.is_empty() && address == state.me;
        let name = if me {
            "You".to_string()
        } else {
            quote_sender(state, Some(raw.as_str())).label().to_string()
        };
        people.push((user_of(raw).to_string(), name.clone()));
        mentions.push(Mention { name: name.into(), me });
    }
    (show_names(&text, &people), mentions)
}

async fn fetch_avatars(client: &Arc<Client>, state: &Shared, inbound: &ChannelSender<Inbound>) {
    let now = chrono::Local::now().timestamp();
    let mut due = state.with(|state| db::avatars_due(&state.db, now));
    let dir = media_dir().with_file_name("avatars");
    if let Err(error) = ensure_private_cache_dir(&dir) {
        log::error!("could not secure the avatar cache: {error}");
        return;
    }
    while !due.is_empty() {
        let mut failed = Vec::new();
        for chat in due {
            let Ok(jid) = chat.parse::<Jid>() else {
                continue;
            };
            match fetch_avatar(client, &jid, dir.clone(), &chat).await {
                Ok(Some(path)) => {
                    store_avatar(state, &chat, Some(&path));
                    inbound
                        .send(Inbound::Avatar {
                            chat,
                            path: Some(path),
                        })
                        .await
                        .ok();
                }
                Ok(None) => {
                    let now = chrono::Local::now().timestamp();
                    state.with(|state| db::set_avatar(&state.db, &chat, None, now)).ok();
                }
                Err(()) => failed.push(chat),
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        due = failed;
        if !due.is_empty() {
            tokio::time::sleep(AVATAR_RETRY).await;
        }
    }
}

async fn picture_changed(
    client: Arc<Client>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
    chat: String,
    removed: bool,
) {
    let known = state.with(|state| {
        state
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1)",
                [&chat],
                |row| row.get::<_, bool>(0),
            )
            .ok()
    });
    if known != Some(true) {
        return;
    }
    let path = if removed {
        None
    } else {
        let Ok(jid) = chat.parse::<Jid>() else {
            return;
        };
        let dir = media_dir().with_file_name("avatars");
        if let Err(error) = ensure_private_cache_dir(&dir) {
            log::error!("could not secure the avatar cache: {error}");
            return;
        }
        match fetch_avatar(&client, &jid, dir, &chat).await {
            Ok(path) => path,
            Err(()) => {
                // Marked as never checked, so the next connection fetches it again.
                state.with(|state| db::set_avatar(&state.db, &chat, None, 0)).ok();
                return;
            }
        }
    };
    store_avatar(&state, &chat, path.as_deref());
    inbound.send(Inbound::Avatar { chat, path }).await.ok();
}

fn store_avatar(state: &Shared, chat: &str, path: Option<&str>) {
    let unused = state.with(|state| {
        db::replace_avatar(&state.db, chat, path, chrono::Local::now().timestamp())
            .ok()
            .flatten()
    });
    if let Some(file) = unused {
        std::fs::remove_file(file).ok();
    }
}

async fn fetch_avatar(
    client: &Client,
    jid: &Jid,
    dir: PathBuf,
    chat: &str,
) -> Result<Option<String>, ()> {
    let target = if jid.is_group() {
        ProfilePictureTarget::Group(jid)
    } else {
        ProfilePictureTarget::Contact(jid)
    };
    let lookup = client
        .pictures()
        .lookup(ProfilePictureRequest::new(target, ProfilePictureType::Preview))
        .await
        .map_err(|_| ())?;
    let Some(picture) = lookup.into_found() else {
        return Ok(None);
    };
    let url = picture.url.clone();
    // A new name for every picture, so that the window does not keep showing the one it has loaded.
    let name: String = format!("{chat}{}", picture.id)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let file = dir.join(format!("{name}.jpg"));
    tokio::task::spawn_blocking(move || {
        let request = ureq::get(&url).config().timeout_global(Some(AVATAR_TIMEOUT)).build();
        let bytes = request.call().ok()?.body_mut().read_to_vec().ok()?;
        let key = crate::security::data_key().ok()?;
        crate::security::write_media_file(&file, &bytes, &key).ok()?;
        Some(file.to_string_lossy().to_string())
    })
    .await
    .ok()
    .flatten()
    .map(Some)
    .ok_or(())
}

fn outgoing(
    id: &str,
    sent_at: i64,
    text: SharedString,
    media: Media,
    attachment: Option<Attachment>,
) -> Message {
    Message {
        id: 0,
        wire_id: Some(id.to_string().into()),
        sender: Sender::Me,
        sender_jid: None,
        sent_at: local_time(sent_at),
        text,
        media,
        link: None,
        quote: None,
        delivery: Delivery::Sent,
        attachment,
        edited: false,
        revoked: false,
        reactions: Vec::new(),
        mentions: Vec::new(),
        starred: false,
    }
}

fn record_sent(
    state: &Shared,
    chat: &str,
    message: Message,
    keys: Option<MediaKeys>,
    thumb: Option<Vec<u8>>,
    sent_at: i64,
) -> Result<(), String> {
    state.with(|state| -> Result<(), String> {
        let stored = StoredMessage {
            chat: chat.to_string(),
            sender_name: String::new(),
            message,
            keys,
            thumb,
            expires: db::expires_at(sent_at, db::chat_timer(&state.db, chat)),
        };
        db::save_messages(&mut state.db, &[stored]).map_err(|error| error.to_string())?;
        touch_chat(&state.db, chat, sent_at).map_err(|error| error.to_string())
    })
}

fn with_chat_timer(state: &Shared, chat: &str, message: &mut wa::Message) {
    let timer = state.with(|state| db::chat_timer(&state.db, chat));
    if timer > 0 {
        message.set_ephemeral_expiration(timer);
    }
}

/**
 * @name mime_for
 * @description Guesses a MIME type from a file extension, for uploads.
 *
 * @example
 * assert_eq!(mime_for(Path::new("a.jpg")), "image/jpeg");
 */
pub fn mime_for(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" => "video/mp4",
        "ogg" | "opus" => "audio/ogg; codecs=opus",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "amr" => "audio/amr",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

fn target_ref<'a>(
    chat: &'a Jid,
    id: &str,
    sender: Option<&'a Jid>,
    from_me: bool,
) -> Option<MessageRef<'a>> {
    MessageRef::new(chat, MessageId_::new(id).ok()?, sender, from_me).ok()
}

async fn react(client: &Arc<Client>, state: &Shared, chat: &str, wire_id: &str, emoji: &str) -> Result<(), String> {
    let chat_jid = chat.parse::<Jid>().map_err(|error| error.to_string())?;
    let (sender, from_me) = state
        .with(|state| db::message_origin(&state.db, chat, wire_id))
        .ok_or("the message is not stored on this computer")?;
    let sender = sender.parse::<Jid>().ok();
    let target = target_ref(&chat_jid, wire_id, sender.as_ref().filter(|_| !from_me), from_me)
        .ok_or("this message cannot be reacted to")?;
    client.send_reaction(&target, emoji).await.map_err(|error| error.to_string())?;
    store_locally(state, |db| db::save_reaction(db, chat, wire_id, "me", emoji))
}

async fn vote(client: &Arc<Client>, state: &Shared, chat: &str, poll_id: &str, options: &[String]) -> Result<(), String> {
    let chat_jid = chat.parse::<Jid>().map_err(|error| error.to_string())?;
    let (poll, me) = state
        .with(|state| db::poll(&state.db, chat, poll_id).map(|poll| (poll, state.me.clone())))
        .ok_or("the poll is not stored on this computer")?;
    let secret = poll
        .secret
        .as_deref()
        .and_then(|s| MessageSecret::try_from(s).ok())
        .ok_or("your phone did not share the key of this poll, vote on your phone instead")?;
    let creator_text = if poll.creator == "me" { me.clone() } else { poll.creator.clone() };
    let creator = creator_text.parse::<Jid>().map_err(|error| error.to_string())?;
    let from_me = creator_text == me;
    let message = target_ref(&chat_jid, poll_id, (!from_me).then_some(&creator), from_me)
        .ok_or("this poll cannot be voted on")?;
    let target = PollRef::new(message, &creator, &secret).map_err(|error| error.to_string())?;
    client.polls().vote(&target, options).await.map_err(|error| error.to_string())?;
    let hashes: Vec<Vec<u8>> = options
        .iter()
        .map(|name| whatsapp_rust::wacore::poll::compute_option_hash(name).to_vec())
        .collect();
    store_locally(state, |db| db::save_vote(db, chat, poll_id, "me", &hashes))
}

pub(crate) fn photo_preview(data: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let image = image::load_from_memory(data).ok()?;
    let (width, height) = (image.width(), image.height());
    let thumb = image.thumbnail(96, 96);
    let mut out = std::io::Cursor::new(Vec::new());
    thumb
        .to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some((out.into_inner(), width, height))
}

async fn send_file(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    path: &str,
    shown_name: Option<&str>,
    voice: Option<VoiceNote>,
    as_document: bool,
    caption: &str,
    context: Option<wa::ContextInfo>,
) -> Option<SentFile> {
    let jid = chat.parse::<Jid>().ok()?;
    let file = Path::new(path).to_path_buf();
    let key = crate::security::data_key().ok()?;
    let input_file = file.clone();
    let data = tokio::task::spawn_blocking(move || crate::security::read_media_file(&input_file, &key))
        .await
        .ok()?
        .ok()?;
    let is_gif = crate::video::is_gif(&file);
    let (data, video) = if voice.is_none() && crate::video::is_video(&file) {
        let input = file.clone();
        tokio::task::spawn_blocking(move || match crate::video::prepare(&input, &data, &media_dir()) {
            Ok(mut video) => (video.converted.take().unwrap_or(data), Some(video)),
            Err(error) => {
                log::warn!("sending a video as a file: {error}");
                (data, None)
            }
        })
        .await
        .ok()?
    } else {
        (data, None)
    };
    let (data, length) = if voice.is_none() && !as_document && caption.is_empty() && crate::audio::is_audio(&file) {
        tokio::task::spawn_blocking(move || {
            let length = crate::audio::probe(&data).map_err(|error| log::warn!("sending audio as a file: {error}")).ok();
            (data, length)
        })
        .await
        .ok()?
    } else {
        (data, None)
    };
    let mime = if video.is_some() { "video/mp4" } else { mime_for(&file) };
    let is_photo = voice.is_none() && crate::files::is_photo(&file);
    let (media_type, kind) = if voice.is_some() || length.is_some() {
        (MediaType::Audio, "audio")
    } else if is_photo {
        (MediaType::Image, "image")
    } else if video.is_some() {
        (MediaType::Video, "video")
    } else {
        (MediaType::Document, "document")
    };
    let preview = if is_photo {
        let copy = data.clone();
        tokio::task::spawn_blocking(move || photo_preview(&copy)).await.ok().flatten()
    } else {
        None
    };
    let upload = client
        .upload(data, media_type, UploadOptions::default())
        .await
        .map_err(|error| log::error!("upload failed: {error}"))
        .ok()?;
    let caption = (!caption.is_empty()).then(|| caption.to_string());
    let context = context.map(MessageField::some).unwrap_or_default();
    let mut message = wa::Message::default();
    let name = shown_name
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| file.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "File".to_string());
    let media = match (kind, &video) {
        ("audio", _) => {
            let mut audio = wa::message::AudioMessage::default();
            audio.url = Some(upload.url.clone());
            audio.direct_path = Some(upload.direct_path.clone());
            audio.media_key = Some(upload.media_key.to_vec());
            audio.file_sha256 = Some(upload.file_sha256.to_vec());
            audio.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            audio.file_length = Some(upload.file_length);
            audio.media_key_timestamp = Some(upload.media_key_timestamp);
            audio.mimetype = Some(mime.to_string());
            audio.context_info = context;
            audio.ptt = Some(voice.is_some());
            audio.seconds = voice.as_ref().map_or(length, |note| Some(note.seconds));
            audio.waveform = voice.as_ref().filter(|note| !note.waveform.is_empty()).map(|note| note.waveform.to_vec());
            audio.streaming_sidecar = upload.streaming_sidecar.clone();
            message.audio_message = MessageField::some(audio);
            match voice {
                Some(note) => Media::Voice(note),
                None => Media::File(crate::audio::shown(&name, length.unwrap_or(0))),
            }
        }
        ("video", Some(shown)) => {
            let mut video = wa::message::VideoMessage::default();
            video.url = Some(upload.url.clone());
            video.direct_path = Some(upload.direct_path.clone());
            video.media_key = Some(upload.media_key.to_vec());
            video.file_sha256 = Some(upload.file_sha256.to_vec());
            video.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            video.file_length = Some(upload.file_length);
            video.media_key_timestamp = Some(upload.media_key_timestamp);
            video.streaming_sidecar = upload.streaming_sidecar.clone();
            video.mimetype = Some(mime.to_string());
            video.caption = caption;
            video.context_info = context;
            video.jpeg_thumbnail = photo_preview(&shown.frame).map(|(thumb, _, _)| thumb);
            video.width = Some(shown.width);
            video.height = Some(shown.height);
            video.seconds = Some(shown.seconds);
            video.gif_playback = Some(is_gif);
            message.video_message = MessageField::some(video);
            Media::Video {
                seconds: shown.seconds,
                gif: is_gif,
            }
        }
        ("image", _) => {
            let mut image = wa::message::ImageMessage::default();
            image.url = Some(upload.url.clone());
            image.direct_path = Some(upload.direct_path.clone());
            image.media_key = Some(upload.media_key.to_vec());
            image.file_sha256 = Some(upload.file_sha256.to_vec());
            image.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            image.file_length = Some(upload.file_length);
            image.media_key_timestamp = Some(upload.media_key_timestamp);
            image.mimetype = Some(mime.to_string());
            image.caption = caption;
            image.context_info = context;
            if let Some((thumb, width, height)) = &preview {
                image.jpeg_thumbnail = Some(thumb.clone());
                image.width = Some(*width);
                image.height = Some(*height);
            }
            message.image_message = MessageField::some(image);
            Media::Photo
        }
        _ => {
            let mut document = wa::message::DocumentMessage::default();
            document.url = Some(upload.url.clone());
            document.direct_path = Some(upload.direct_path.clone());
            document.media_key = Some(upload.media_key.to_vec());
            document.file_sha256 = Some(upload.file_sha256.to_vec());
            document.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            document.file_length = Some(upload.file_length);
            document.media_key_timestamp = Some(upload.media_key_timestamp);
            document.mimetype = Some(mime.to_string());
            document.file_name = Some(name.clone());
            document.title = Some(name.clone());
            document.caption = caption;
            document.context_info = context;
            message.document_message = MessageField::some(document);
            Media::File(FileInfo {
                name: name.clone().into(),
                meta: size_label(Some(upload.file_length)).into(),
            })
        }
    };
    with_chat_timer(state, chat, &mut message);
    let sent = client
        .send_message(jid, message)
        .await
        .map_err(|error| log::error!("send failed: {error}"))
        .ok()?;
    let keys = MediaKeys {
        direct_path: upload.direct_path,
        media_key: upload.media_key.to_vec(),
        sha: upload.file_sha256.to_vec(),
        enc: Some(upload.file_enc_sha256.to_vec()),
        len: upload.file_length,
        kind: kind.to_string(),
        mime: mime.to_string(),
    };
    Some(SentFile {
        id: sent.message_id.to_string(),
        media,
        keys,
        video: video.map(|video| VideoPreview {
            width: video.width,
            height: video.height,
            frame: video.frame,
        }),
    })
}

/**
 * @name media_dir
 * @description Where downloaded media is cached.
 *
 * @example
 * let file = media_dir().join("photo.jpg");
 */
pub fn media_dir() -> PathBuf {
    crate::folders::cache_folder().join("media")
}

fn ensure_private_cache_dir(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        set_private_directory_permissions(parent)?;
    }
    std::fs::create_dir_all(path)?;
    set_private_directory_permissions(path)
}

fn set_private_directory_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

async fn reupload(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    wire_id: &str,
    media_key: &[u8],
) -> Option<String> {
    let chat_jid = chat.parse::<Jid>().ok()?;
    let (sender, from_me) = state.with(|state| db::message_origin(&state.db, chat, wire_id))?;
    let sender = sender.parse::<Jid>().ok();
    let key: [u8; 32] = media_key.try_into().ok()?;
    let target = target_ref(&chat_jid, wire_id, sender.as_ref().filter(|_| !from_me), from_me)?;
    let result = client
        .media_reupload()
        .request(&MediaReuploadRequest {
            target,
            media_key: &key,
        })
        .await
        .map_err(|error| log::error!("re-upload request failed: {error}"))
        .ok()?;
    match result {
        MediaRetryResult::Success { direct_path, .. } => {
            state.with(|state| db::update_direct_path(&state.db, chat, wire_id, &direct_path)).ok();
            Some(direct_path)
        }
        _ => None,
    }
}

async fn download(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    wire_id: &str,
    name: Option<&str>,
) -> Option<String> {
    let keys = state.with(|state| db::media_keys(&state.db, chat, wire_id))?;
    let media_type = match keys.kind.as_str() {
        "image" => MediaType::Image,
        "video" => MediaType::Video,
        "audio" => MediaType::Audio,
        "sticker" => MediaType::Sticker,
        _ => MediaType::Document,
    };
    let first = match &keys.enc {
        Some(enc) => DownloadParams::encrypted(
            keys.direct_path.clone(),
            &keys.media_key,
            &keys.sha,
            enc,
            keys.len,
            media_type,
        ),
        None => DownloadParams::reupload(keys.direct_path.clone(), &keys.media_key, &keys.sha, keys.len, media_type),
    }
    .ok()?;
    let bytes = match client.download(&first, DownloadLimits::default()).await {
        Ok(bytes) => bytes,
        Err(error) => {
            log::error!("download failed, asking the phone to upload it again: {error}");
            let path = reupload(client, state, chat, wire_id, &keys.media_key).await?;
            let params =
                DownloadParams::reupload(path, &keys.media_key, &keys.sha, keys.len, media_type).ok()?;
            client
                .download(&params, DownloadLimits::default())
                .await
                .map_err(|error| log::error!("download after re-upload failed: {error}"))
                .ok()?
        }
    };
    let dir = media_dir();
    ensure_private_cache_dir(&dir).ok()?;
    let stem = crate::stickers::file_stem(&keys.sha);
    let file = dir.join(crate::files::cached_name(&stem, name, &keys.mime));
    let key = crate::security::data_key().ok()?;
    let output_file = file.clone();
    tokio::task::spawn_blocking(move || crate::security::write_media_file(&output_file, &bytes, &key))
        .await
        .ok()?
        .ok()?;
    let path = file.to_string_lossy().to_string();
    state.with(|state| db::set_local_path(&state.db, chat, wire_id, &path)).ok();
    Some(path)
}

fn touch_chat(db: &Connection, chat: &str, ts: i64) -> rusqlite::Result<()> {
    db::save_chat(
        db,
        &ChatPatch {
            jid: chat.to_string(),
            name: None,
            group: chat.ends_with("@g.us"),
            pinned: None,
            muted: None,
            unread: None,
            last_ts: Some(ts),
            archived: None,
            muted_until: None,
        },
    )
}

async fn handle(
    event: Arc<Event>,
    client: Arc<Client>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
    logged_out: Arc<std::sync::atomic::AtomicBool>,
    calls: Calls,
) {
    match &*event {
        Event::PairingQrCode(qr) => {
            inbound.send(Inbound::Qr(qr.code.clone())).await.ok();
        }
        Event::PairingCode(pairing) => {
            let (code, valid_for) = (pairing.code.clone(), pairing.timeout);
            inbound.send(Inbound::LinkCode { code, valid_for }).await.ok();
        }
        Event::PairingCodeError(failed) => {
            log::error!("could not link with a code: {}", failed.error);
            let problem = link_code_problem(failed.rejection).to_string();
            inbound.send(Inbound::LinkCodeFailed(problem)).await.ok();
        }
        Event::PairingCodeRefresh(_) => {
            let problem = "That code no longer works. Get a new one.".to_string();
            inbound.send(Inbound::LinkCodeFailed(problem)).await.ok();
        }
        Event::PairSuccess(_) => {
            state.with(|state| {
                db::set_meta(&state.db, "linked", "1").ok();
                // A new link gets your name with its first sync.
                db::set_meta(&state.db, "name_asked", "1").ok();
            });
            inbound.send(Inbound::Linked).await.ok();
        }
        Event::Connected(_) => {
            state.with(|state| {
                db::set_meta(&state.db, "linked", "1").ok();
                if let Some(me) = client.pn() {
                    if let Some(lid) = client.lid() {
                        remember_alias(state, &lid, &me).ok();
                    }
                    let me = me.to_non_ad_string();
                    db::set_meta(&state.db, "me_jid", &me).ok();
                    state.me = me;
                }
            });
            inbound.send(Inbound::Linked).await.ok();
            inbound.send(Inbound::Online).await.ok();
            announce_presence(&client, crate::plus::current().hide_online).await;
            let name = client.push_name();
            if !name.is_empty() && name != UNNAMED {
                inbound.send(Inbound::Me(name)).await.ok();
            }
            if profile::name_missing(&state) {
                tokio::spawn(profile::recover_name(client.clone(), state.clone()));
            }
        }
        Event::SelfPushNameUpdated(update) => {
            if !update.new_name.is_empty() && update.new_name != UNNAMED {
                profile::remember_name(&state, &update.new_name);
                let name = update.new_name.clone();
                inbound.send(Inbound::Me(name)).await.ok();
            }
        }
        Event::Disconnected(_) => {
            inbound.send(Inbound::Connecting).await.ok();
        }
        Event::ConnectFailure(_)
        | Event::StreamError(_)
        | Event::PairError(_)
        | Event::QrScannedWithoutMultidevice(_) => {
            match &*event {
                Event::PairError(error) => log::error!("linking failed: {}", error.error),
                Event::StreamError(error) => log::error!("WhatsApp stream error: {}", error.code),
                _ => {}
            }
            if let Some(Failure::Passes(message)) = failure(&event) {
                inbound.send(Inbound::Trouble(message)).await.ok();
            }
        }
        Event::LoggedOut(_) => {
            logged_out.store(true, std::sync::atomic::Ordering::SeqCst);
            if let Err(error) = state.with(State::erase) {
                report(&inbound, format!("Could not remove your local messages: {error}")).await;
            }
            inbound.send(Inbound::LoggedOut).await.ok();
        }
        Event::Messages(batch) => {
            let live = match state.with(|state| live_messages(state, batch)) {
                Ok(live) => live,
                Err(error) => {
                    log::error!("could not save incoming messages: {error}");
                    inbound.send(Inbound::Error(format!("Could not process incoming messages: {error}"))).await.ok();
                    return;
                }
            };
            for group in &live.new_groups {
                name_group(&client, &state, group).await;
            }
            if !live.stored.is_empty() {
                inbound.send(Inbound::Messages(live.stored)).await.ok();
            }
            if !live.changes.is_empty() {
                inbound.send(Inbound::Changed(live.changes)).await.ok();
            }
            let mut threads = live.threads;
            for vote in live.votes {
                if let Some(chat) = record_vote(&client, &state, vote).await {
                    threads.push(chat);
                }
            }
            threads.sort();
            threads.dedup();
            for chat in threads {
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            if live.unknown_chat || live.timer_changed {
                inbound.send(Inbound::Reload).await.ok();
            }
        }
        Event::Receipt(receipt) => {
            let delivery = match receipt.r#type {
                ReceiptType::Delivered => Delivery::Delivered,
                ReceiptType::Read | ReceiptType::Played => Delivery::Read,
                _ => return,
            };
            receipts::received(receipt, delivery, &client, &state, &inbound).await;
        }
        Event::FavoriteStickerUpdate(update) => {
            stickers::favorite_from_phone(update, &state, &inbound).await;
        }
        Event::RemoveRecentStickerUpdate(update) => {
            stickers::removed_from_phone(update, &state, &inbound).await;
        }
        Event::ChatPresence(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.source.chat));
            let typing = !matches!(update.state, ChatActivity::Idle);
            inbound.send(Inbound::Typing { chat, typing }).await.ok();
        }
        Event::HistorySync(history) => {
            let progress = history.progress();
            inbound.send(Inbound::Syncing(progress)).await.ok();
            let erased = state.with(State::expect_history);
            // Its own task keeps the few event workers free for messages and calls.
            let history = history.clone();
            tokio::spawn(save_history(history, erased, client.clone(), state.clone(), inbound.clone()));
        }
        Event::OfflineSyncCompleted(_) => {
            inbound.send(Inbound::Synced).await.ok();
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::ContactUpdate(update) => {
            state.with(|state| {
                let jid = update.jid.to_non_ad().to_string();
                let name = update
                    .action
                    .full_name
                    .clone()
                    .or_else(|| update.action.first_name.clone())
                    .unwrap_or_default();
                db::save_name(&state.db, &jid, &name, NameRank::Contact).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::Presence(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.from));
            let text = match update.status {
                PresenceStatus::Available => Some("online".to_string()),
                _ => update.last_seen.map(|seen| {
                    let at = local_time(seen.as_secs());
                    let day = if at.date() == chrono::Local::now().date_naive() {
                        "today".to_string()
                    } else {
                        at.format("%-d %b").to_string()
                    };
                    format!("last seen {day} at {}", at.format("%H:%M"))
                }),
            };
            inbound.send(Inbound::Presence { chat, text }).await.ok();
        }
        Event::DeleteChatUpdate(update) => {
            let until = removal::cutoff(
                update.action.message_range.as_option(),
                update.action_timestamp,
            );
            removal::from_phone(&state, &inbound, &update.jid, move |db, chat| {
                db::delete_chat(db, chat, until, 0)
            })
            .await;
        }
        Event::ClearChatUpdate(update) => {
            let until = removal::cutoff(
                update.action.message_range.as_option(),
                update.action_timestamp,
            );
            let delete_starred = update.delete_starred;
            removal::from_phone(&state, &inbound, &update.jid, move |db, chat| {
                db::clear_chat(db, chat, until, 0, delete_starred)
            })
            .await;
        }
        Event::DeleteMessageForMeUpdate(update) => {
            let message_id = update.message_id.clone();
            removal::from_phone(&state, &inbound, &update.chat_jid, move |db, chat| {
                db::delete_message(db, chat, &message_id)
            })
            .await;
        }
        Event::GroupUpdate(update) => groups::changed(update, &client, &state, &inbound).await,
        Event::PictureUpdate(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.jid));
            tokio::spawn(picture_changed(
                client.clone(),
                state.clone(),
                inbound.clone(),
                chat,
                update.removed,
            ));
        }
        Event::UserAboutUpdate(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.jid));
            let about = Some(update.status.clone());
            inbound
                .send(Inbound::Info(InfoAnswer::About { chat, about }))
                .await
                .ok();
        }
        Event::ArchiveUpdate(update) => {
            state.with(|state| {
                let chat = normalize(&state.aliases, &update.jid);
                let archived = update.action.archived.unwrap_or(false);
                state.change(move |db| db::set_archived(db, &chat, archived)).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::PinUpdate(update) => {
            patch_flags(&state, &update.jid, update.action.pinned, None, None);
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::MuteUpdate(update) => {
            let until = update.action.mute_end_timestamp.and_then(mute_end);
            patch_flags(&state, &update.jid, None, update.action.muted.map(|muted| (muted, until)), None);
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::MarkChatAsReadUpdate(update) => {
            let unread = if update.action.read.unwrap_or(true) { 0 } else { 1 };
            patch_flags(&state, &update.jid, None, None, Some(unread));
            state.with(|state| {
                let chat = normalize(&state.aliases, &update.jid);
                db::drop_unsent_mark(&state.db, &chat).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::IncomingCall(call) => match &call.action {
            CallAction::Offer { caller_pn, .. } => {
                let chat = state.with(|state| normalize(&state.aliases, caller_pn.as_ref().unwrap_or(&call.from)));
                calls.ring(call, chat);
            }
            CallAction::Terminate { call_id, .. } => calls.stop_ringing(call_id),
            _ => {}
        },
        Event::MissedCall(call) => calls.stop_ringing(&call.call_id),
        Event::CallEndedElsewhere(call) => calls.stop_ringing(&call.call_id),
        Event::UndecryptableMessage(missing) if missing.unavailable_type == UnavailableType::ViewOnce => {
            match state.with(|state| view_once_placeholder(state, &missing.info)) {
                Ok(Some(stored)) => {
                    inbound.send(Inbound::Messages(vec![stored])).await.ok();
                }
                Ok(None) => {}
                Err(error) => log::error!("could not save a view once message: {error}"),
            }
        }
        Event::StarUpdate(update) => {
            state.with(|state| {
                let chat = normalize(&state.aliases, &update.chat_jid);
                set_star(&state.db, &chat, &update.message_id, update.action.starred.unwrap_or(false)).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        _ => {}
    }
}

async fn save_history(
    history: Box<LazyHistorySync>,
    erased: u64,
    client: Arc<Client>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
) {
    let progress = history.progress();
    let database = state.clone();
    let imported = tokio::task::spawn_blocking(move || {
        let _turn = database.importing.blocking_lock();
        let failure = history.get().and_then(|parsed| import_history(&database, erased, parsed));
        let votes = database.with(|state| state.history_written(erased));
        (failure, votes)
    })
    .await;
    if let Ok((failure, votes)) = imported {
        for vote in votes {
            record_vote(&client, &state, vote).await;
        }
        if let Some(error) = failure {
            report(&inbound, format!("Some older messages could not be saved: {error}")).await;
        }
    }
    inbound.send(Inbound::History).await.ok();
    if progress.is_none_or(|p| p >= 100) {
        inbound.send(Inbound::Synced).await.ok();
    }
}

// Like WhatsApp with read receipts off: read-self tells our own devices only, so the sender sees no blue ticks.
async fn mark_read_quietly(client: &Client, chat: &Jid, ids: &[&str]) -> bool {
    let now = chrono::Utc::now().timestamp().to_string();
    for chunk in ids.chunks(256) {
        let Some((first, rest)) = chunk.split_first() else {
            continue;
        };
        let mut receipt = whatsapp_rust::NodeBuilder::new("receipt")
            .attr("to", chat)
            .attr("type", "read-self")
            .attr("id", *first)
            .attr("t", now.as_str());
        if !rest.is_empty() {
            let items: Vec<_> = rest.iter().map(|id| whatsapp_rust::NodeBuilder::new("item").attr("id", *id).build()).collect();
            receipt = receipt.children(vec![whatsapp_rust::NodeBuilder::new("list").children(items).build()]);
        }
        if let Err(error) = client.send_node(receipt.build()).await {
            log::error!("could not mark messages read on your other devices: {error}");
            return false;
        }
    }
    true
}

fn view_once_placeholder(state: &mut State, info: &MessageInfo) -> rusqlite::Result<Option<StoredMessage>> {
    let source = &info.source;
    if skip_chat(&source.chat) {
        return Ok(None);
    }
    let chat = normalize(&state.aliases, &source.chat);
    let sender_jid = normalize(&state.aliases, &source.sender);
    let push_name = if source.is_from_me { String::new() } else { info.push_name.to_string() };
    if !push_name.is_empty() {
        db::save_name(&state.db, &sender_jid, &push_name, NameRank::PushName)?;
    }
    let ts = info.timestamp.as_secs();
    db::save_chat(
        &state.db,
        &ChatPatch {
            jid: chat.clone(),
            name: None,
            group: source.is_group,
            pinned: None,
            muted: None,
            unread: None,
            last_ts: Some(ts),
            archived: None,
            muted_until: None,
        },
    )?;
    if !source.is_from_me {
        state.count_unread(&chat)?;
    }
    let expires = db::expires_at(ts, db::chat_timer(&state.db, &chat));
    let stored = StoredMessage {
        chat,
        sender_name: push_name.clone(),
        keys: None,
        thumb: None,
        expires,
        message: Message {
            id: 0,
            wire_id: Some(info.id.to_string().into()),
            sender: if source.is_from_me {
                Sender::Me
            } else if push_name.is_empty() {
                Sender::Contact(phone_label(&sender_jid).into())
            } else {
                Sender::Contact(push_name.into())
            },
            sender_jid: Some(sender_jid.into()),
            sent_at: local_time(ts),
            text: SharedString::default(),
            media: Media::ViewOnce("View once message".into()),
            link: None,
            quote: None,
            delivery: if source.is_from_me { Delivery::Sent } else { Delivery::Read },
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        },
    };
    db::save_messages(&mut state.db, std::slice::from_ref(&stored))?;
    Ok(Some(stored))
}

fn patch_flags(
    state: &Shared,
    jid: &Jid,
    pinned: Option<bool>,
    muted: Option<(bool, Option<i64>)>,
    unread: Option<u32>,
) {
    state.with(|state| {
        let chat = normalize(&state.aliases, jid);
        let patch = ChatPatch {
            group: chat.ends_with("@g.us"),
            jid: chat,
            name: None,
            pinned,
            muted: muted.map(|(muted, _)| muted),
            unread,
            last_ts: None,
            archived: None,
            muted_until: muted.and_then(|(_, until)| until),
        };
        if let Some(count) = unread {
            state.marked(&patch.jid, count);
            db::save_chat(&state.db, &patch).ok();
        } else {
            state.change(move |db| db::save_chat(db, &patch)).ok();
        }
    });
}

async fn name_group(client: &Arc<Client>, state: &Shared, group: &str) {
    let Ok(jid) = group.parse::<Jid>() else {
        return;
    };
    let Ok(meta) = client.groups().fetch_metadata(&jid).await else {
        return;
    };
    let Some(subject) = meta.subject.filter(|s| !s.is_empty()) else {
        return;
    };
    state.with(|state| {
        db::save_chat(
            &state.db,
            &ChatPatch {
                jid: group.to_string(),
                name: Some(subject),
                group: true,
                pinned: None,
                muted: None,
                unread: None,
                last_ts: None,
                archived: None,
                muted_until: None,
            },
        )
        .ok();
    });
}

fn normalize(aliases: &HashMap<String, String>, jid: &Jid) -> String {
    let plain = jid.to_non_ad().to_string();
    if jid.is_lid()
        && let Some(pn) = aliases.get(&plain)
    {
        return pn.clone();
    }
    plain
}

fn remember_alias(state: &mut State, a: &Jid, b: &Jid) -> rusqlite::Result<()> {
    let (lid, pn) = match (a.is_lid(), b.is_pn(), b.is_lid(), a.is_pn()) {
        (true, true, _, _) => (a, b),
        (_, _, true, true) => (b, a),
        _ => return Ok(()),
    };
    let lid = lid.to_non_ad().to_string();
    let pn = pn.to_non_ad().to_string();
    if state.aliases.get(&lid) != Some(&pn) {
        db::save_alias(&state.db, &lid, &pn)?;
        crate::marked::follow_alias(&state.db, &lid, &pn)?;
        crate::receipts::follow_alias(&state.db, &lid, &pn)?;
        state.aliases.insert(lid, pn);
    }
    Ok(())
}

fn skip_chat(jid: &Jid) -> bool {
    jid.is_status_broadcast() || jid.is_newsletter() || jid.is_broadcast_list()
}

fn live_messages(state: &mut State, batch: &MessageBatch) -> rusqlite::Result<Live> {
    let mut live = Live::default();
    for inbound in batch.iter() {
        let info = &inbound.info;
        let source = &info.source;
        if skip_chat(&source.chat) {
            continue;
        }
        if let Some(alt) = &source.sender_alt {
            remember_alias(state, &source.sender, alt)?;
        }
        let chat = normalize(&state.aliases, &source.chat);
        let content = match parse(&inbound.message) {
            Parsed::Content(content) => content,
            Parsed::Edit { target, text } => {
                let (at, id, new) = (chat.clone(), target.clone(), text.clone());
                state.change(move |db| db::apply_edit(db, &at, &id, &new))?;
                live.changes.push(Change {
                    chat,
                    wire_id: target,
                    text: Some(text),
                    revoked: false,
                });
                continue;
            }
            Parsed::Revoke { target } => {
                let (at, id) = (chat.clone(), target.clone());
                let keep_deleted = crate::plus::current().keep_deleted;
                state.change(move |db| db::apply_revoke(db, &at, &id, keep_deleted))?;
                live.changes.push(Change {
                    chat,
                    wire_id: target,
                    text: None,
                    revoked: true,
                });
                continue;
            }
            Parsed::Reaction { target, emoji } => {
                let sender = if source.is_from_me {
                    "me".to_string()
                } else {
                    normalize(&state.aliases, &source.sender)
                };
                db::save_reaction(&state.db, &chat, &target, &sender, &emoji)?;
                live.threads.push(chat);
                continue;
            }
            Parsed::Timer { seconds } => {
                state.change(move |db| db::set_chat_timer(db, &chat, seconds))?;
                live.timer_changed = true;
                continue;
            }
            Parsed::PollVote { poll_id, payload, iv } => {
                live.votes.push(PendingVote {
                    chat,
                    poll_id,
                    voter: source.sender.to_non_ad(),
                    payload,
                    iv,
                });
                continue;
            }
            Parsed::Skip => continue,
            Parsed::Pin { target, seconds } => {
                let at = info.timestamp.as_secs();
                save_pin(&state.db, &chat, &PinChange::new(target, at, seconds))?;
                live.threads.push(chat);
                continue;
            }
        };
        let sender_jid = normalize(&state.aliases, &source.sender);
        let group = source.is_group;
        let push_name = info.push_name.to_string();
        if !source.is_from_me && !push_name.is_empty() {
            db::save_name(&state.db, &sender_jid, &push_name, NameRank::PushName)?;
        }
        let ts = info.timestamp.as_secs();
        let known: bool = state
            .db
            .query_row("SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1 AND last_ts > 0)", [&chat], |row| row.get(0))?;
        live.unknown_chat |= !known;
        if group && !state.named_groups.contains(&chat) {
            let named: bool = state
                .db
                .query_row("SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1 AND name != '')", [&chat], |row| row.get(0))?;
            if !named {
                live.new_groups.push(chat.clone());
            }
            state.named_groups.insert(chat.clone());
        }
        db::save_chat(
            &state.db,
            &ChatPatch {
                jid: chat.clone(),
                name: None,
                group,
                pinned: None,
                muted: None,
                unread: None,
                last_ts: Some(ts),
                archived: None,
                muted_until: None,
            },
        )?;
        if !source.is_from_me {
            state.count_unread(&chat)?;
        }
        if content.timer > 0 && db::chat_timer(&state.db, &chat) != content.timer {
            db::set_chat_timer(&state.db, &chat, content.timer)?;
            live.timer_changed = true;
        }
        let sender_name = if source.is_from_me { String::new() } else { push_name };
        if source.is_from_me
            && matches!(content.media, Media::Sticker)
            && let Some(keys) = &content.keys
        {
            let file = crate::stickers::StickerFile {
                sha: keys.sha.clone(),
                direct_path: keys.direct_path.clone(),
                media_key: keys.media_key.clone(),
                enc_sha: keys.enc.clone(),
                length: keys.len,
                mime: keys.mime.clone(),
                width: content.width,
                height: content.height,
            };
            crate::stickers::save_sticker(&state.db, &file, None)?;
            crate::stickers::mark_used(&state.db, &file.sha, crate::stickers::millis(ts))?;
        }
        if let Some(poll) = &content.poll {
            let creator = if source.is_from_me {
                state.me.clone()
            } else {
                sender_jid.clone()
            };
            db::save_poll(
                &state.db,
                &chat,
                info.id.as_str(),
                &db::StoredPoll {
                    question: poll.question.clone(),
                    options: poll.options.clone(),
                    selectable: poll.selectable,
                    secret: poll.secret.clone(),
                    creator,
                },
            )?;
        }
        let attachment = attachment_of(&content);
        let quote = content.quote.map(|(target, participant, text)| Quote {
            target: target.map(Into::into),
            sender: quote_sender(state, participant.as_deref()),
            text: text.into(),
        });
        let (text, mentions) = resolve_mentions(state, content.text, &content.mentions);
        live.stored.push(StoredMessage {
            chat,
            sender_name: sender_name.clone(),
            keys: content.keys,
            thumb: content.thumb,
            expires: db::expires_at(ts, content.timer),
            message: Message {
                id: 0,
                wire_id: Some(info.id.to_string().into()),
                sender: if source.is_from_me {
                    Sender::Me
                } else if sender_name.is_empty() {
                    Sender::Contact(phone_label(&sender_jid).into())
                } else {
                    Sender::Contact(sender_name.into())
                },
                sender_jid: Some(sender_jid.into()),
                sent_at: local_time(ts),
                text: text.into(),
                media: content.media,
                link: content.link,
                quote,
                delivery: if source.is_from_me { Delivery::Sent } else { Delivery::Read },
                attachment,
                edited: false,
                revoked: false,
                reactions: Vec::new(),
                mentions,
                starred: false,
            },
        });
    }
    db::save_messages(&mut state.db, &live.stored)?;
    Ok(live)
}

#[derive(Default)]
struct Live {
    stored: Vec<StoredMessage>,
    new_groups: Vec<String>,
    unknown_chat: bool,
    timer_changed: bool,
    changes: Vec<Change>,
    threads: Vec<String>,
    votes: Vec<PendingVote>,
}

struct PendingVote {
    chat: String,
    poll_id: String,
    voter: Jid,
    payload: Vec<u8>,
    iv: Vec<u8>,
}

async fn record_vote(client: &Arc<Client>, state: &Shared, vote: PendingVote) -> Option<String> {
    let (poll, vote) = state.with(|state| {
        let found = db::poll(&state.db, &vote.chat, &vote.poll_id);
        match found {
            Some(poll) => Some((poll, vote)),
            None => {
                // The poll may be in history that is not written yet, so the vote is tried again after it.
                if state.meanwhile.imports > 0 {
                    state.meanwhile.votes.push(vote);
                }
                None
            }
        }
    })?;
    let secret = poll.secret?;
    let creator = poll.creator.parse::<Jid>().ok()?;
    let hashes = client
        .polls()
        .decrypt_vote_raw(
            PollVoteCiphertext {
                enc_payload: &vote.payload,
                enc_iv: &vote.iv,
            },
            &secret,
            &vote.poll_id,
            &creator,
            &vote.voter,
        )
        .await
        .ok()?;
    state
        .with(|state| {
            let voter = normalize(&state.aliases, &vote.voter);
            let voter = if voter == state.me { "me".to_string() } else { voter };
            db::save_vote(&state.db, &vote.chat, &vote.poll_id, &voter, &hashes)
        })
        .ok()?;
    Some(vote.chat)
}

pub struct Change {
    pub chat: String,
    pub wire_id: String,
    pub text: Option<String>,
    pub revoked: bool,
}

fn attachment_of(content: &Content) -> Option<Attachment> {
    content.keys.as_ref().map(|_| Attachment {
        width: content.width,
        height: content.height,
        thumb: content.thumb.as_deref().and_then(thumbnail),
        path: None,
        transfer: Transfer::Idle,
    })
}

fn quote_sender(state: &State, participant: Option<&str>) -> Sender {
    let Some(participant) = participant.filter(|p| !p.is_empty()) else {
        return Sender::Me;
    };
    let jid = participant
        .parse::<Jid>()
        .map(|jid| normalize(&state.aliases, &jid))
        .unwrap_or_else(|_| participant.to_string());
    let name: Option<String> = state
        .db
        .query_row("SELECT name FROM names WHERE jid = ?1", [&jid], |row| row.get(0))
        .ok();
    Sender::Contact(name.unwrap_or_else(|| phone_label(&jid)).into())
}

fn import_history(database: &Database, erased: u64, history: &wa::HistorySync) -> Option<rusqlite::Error> {
    let mut failure = None;
    let mut keep = |result: rusqlite::Result<()>| {
        if let Err(error) = result {
            failure.get_or_insert(error);
        }
    };
    for mappings in history.phone_number_to_lid_mappings.chunks(HISTORY_BATCH) {
        let saved = database.history_part(erased, |state| {
            for mapping in mappings {
                if let (Some(pn), Some(lid)) = (&mapping.pn_jid, &mapping.lid_jid)
                    && let (Ok(pn), Ok(lid)) = (pn.parse::<Jid>(), lid.parse::<Jid>())
                {
                    keep(remember_alias(state, &lid, &pn));
                }
            }
        });
        if let Some(saved) = saved {
            keep(saved);
        }
    }
    for pushnames in history.pushnames.chunks(HISTORY_BATCH) {
        let saved = database.history_part(erased, |state| {
            for push in pushnames {
                if let (Some(id), Some(name)) = (&push.id, &push.pushname)
                    && let Ok(jid) = id.parse::<Jid>()
                {
                    let jid = normalize(&state.aliases, &jid);
                    keep(db::save_name(&state.db, &jid, name, NameRank::PushName));
                }
            }
        });
        if let Some(saved) = saved {
            keep(saved);
        }
    }
    let saved = database.history_part(erased, |state| {
        for sticker in &history.recent_stickers {
            let Some(sha) = sticker.file_sha256.clone() else {
                continue;
            };
            let file = crate::stickers::StickerFile {
                sha,
                direct_path: sticker.direct_path.clone().unwrap_or_default(),
                media_key: sticker.media_key.clone().unwrap_or_default(),
                enc_sha: sticker.file_enc_sha256.clone(),
                length: sticker.file_length.unwrap_or(0),
                mime: sticker.mimetype.clone().unwrap_or_else(|| "image/webp".to_string()),
                width: sticker.width.unwrap_or(0),
                height: sticker.height.unwrap_or(0),
            };
            let used = crate::stickers::millis(sticker.last_sticker_sent_ts.unwrap_or(0)).max(1);
            keep(crate::stickers::save_sticker(&state.db, &file, None));
            keep(crate::stickers::mark_used(&state.db, &file.sha, used));
        }
    });
    if let Some(saved) = saved {
        keep(saved);
    }
    let now = chrono::Local::now().timestamp();
    let mut conversations = history.conversations.iter().peekable();
    while conversations.peek().is_some() {
        let saved = database.history_part(erased, |state| {
            let mut written = 0;
            for conversation in conversations.by_ref() {
                written += import_conversation(state, conversation, now, &mut keep);
                if written >= HISTORY_BATCH {
                    break;
                }
            }
        });
        match saved {
            Some(saved) => keep(saved),
            None => break,
        }
    }
    failure
}

fn import_conversation(
    state: &mut State,
    conversation: &wa::Conversation,
    now: i64,
    keep: &mut impl FnMut(rusqlite::Result<()>),
) -> usize {
    let Ok(raw) = conversation.id.parse::<Jid>() else {
        return 0;
    };
    if skip_chat(&raw) {
        return 0;
    }
    if let Some(pn) = conversation.pn_jid.as_ref().and_then(|pn| pn.parse::<Jid>().ok()) {
        keep(remember_alias(state, &raw, &pn));
    }
    let chat = normalize(&state.aliases, &raw);
    let group = raw.is_group();
    let name = conversation
        .name
        .clone()
        .or_else(|| conversation.display_name.clone())
        .filter(|n| !n.is_empty());
    let mute = conversation.mute_end_time.map(|end| (end != 0, mute_end(end as i64)));
    let muted = mute.map(|(muted, until)| is_muted(muted, until, now));
    let muted_until = mute.and_then(|(_, until)| until);
    let mut stored = Vec::new();
    let mut later = Vec::new();
    let mut last_ts = conversation.conversation_timestamp.map(|t| t as i64);
    for item in &conversation.messages {
        let Some(info) = item.message.as_option() else {
            continue;
        };
        for change in pins_in_history(info) {
            keep(note_pin(&state.db, &chat, &change));
        }
        if let (Some(true), Some(id)) = (info.starred, &info.key.id) {
            keep(note_star(&state.db, &chat, id));
        }
        let Some(message) = info.message.as_option() else {
            continue;
        };
        let mut content = match parse(message) {
            Parsed::Content(content)
                if matches!(content.media, Media::Unsupported) && info.message_stub_type.is_some() =>
            {
                continue;
            }
            Parsed::Content(content) => content,
            Parsed::Skip => continue,
            other => {
                later.push(other);
                continue;
            }
        };
        let key = &info.key;
        let Some(id) = key.id.clone() else {
            continue;
        };
        let from_me = key.from_me.unwrap_or(false);
        let ts = info.message_timestamp.map(|t| t as i64).unwrap_or(0);
        last_ts = Some(last_ts.unwrap_or(0).max(ts));
        if let Media::LiveLocation(live) = &mut content.media {
            let shared = info.duration.filter(|seconds| *seconds > 0);
            live.until = shared.map(|seconds| local_time(ts + i64::from(seconds)));
            if let Some(last) = info.final_live_location.as_option() {
                live.stopped = true;
                live.lat = last.degrees_latitude.unwrap_or(live.lat);
                live.lng = last.degrees_longitude.unwrap_or(live.lng);
            }
        }
        let timer = if content.timer > 0 { content.timer } else { info.ephemeral_duration.unwrap_or(0) };
        let expires = db::expires_at(ts, timer);
        if expires > 0 && expires <= now {
            continue;
        }
        let sender_raw = if group {
            key.participant.clone().or_else(|| info.participant.clone())
        } else if from_me {
            None
        } else {
            Some(chat.clone())
        };
        let sender_jid = sender_raw.as_ref().map(|raw| {
            raw.parse::<Jid>()
                .map(|jid| normalize(&state.aliases, &jid))
                .unwrap_or_else(|_| raw.clone())
        });
        let push_name = info.push_name.clone().unwrap_or_default();
        if let (false, Some(jid)) = (from_me, &sender_jid) {
            keep(db::save_name(&state.db, jid, &push_name, NameRank::PushName));
        }
        let delivery = match info.status.map(|status| status as i32) {
            Some(5) | Some(6) => Delivery::Read,
            Some(4) => Delivery::Delivered,
            _ => Delivery::Sent,
        };
        if let Some(poll) = &content.poll {
            let creator = if from_me {
                state.me.clone()
            } else {
                sender_jid.clone().unwrap_or_else(|| chat.clone())
            };
            let secret = poll.secret.clone().or_else(|| info.message_secret.clone());
            keep(db::save_poll(
                &state.db,
                &chat,
                &id,
                &db::StoredPoll {
                    question: poll.question.clone(),
                    options: poll.options.clone(),
                    selectable: poll.selectable,
                    secret,
                    creator,
                },
            ));
            for update in &info.poll_updates {
                let Some(vote) = update.vote.as_option() else {
                    continue;
                };
                let key = update.poll_update_message_key.as_option();
                let voter = history_actor(state, &chat, group, key);
                keep(db::save_vote(&state.db, &chat, &id, &voter, &vote.selected_options));
            }
        }
        for reaction in &info.reactions {
            let voter = history_actor(state, &chat, group, reaction.key.as_option());
            let emoji = reaction.text.clone().unwrap_or_default();
            keep(db::save_reaction(&state.db, &chat, &id, &voter, &emoji));
        }
        if from_me {
            for receipt in &info.user_receipt {
                let Ok(jid) = receipt.user_jid.parse::<Jid>() else {
                    continue;
                };
                let person = if group { normalize(&state.aliases, &jid) } else { chat.clone() };
                if group && person == state.me {
                    continue;
                }
                let read_at = receipt.read_timestamp.or(receipt.played_timestamp).unwrap_or(0);
                let delivered_at = receipt.receipt_timestamp.unwrap_or(read_at);
                keep(crate::receipts::save_receipt(&state.db, &chat, &id, &person, delivered_at, read_at));
            }
        }
        let attachment = attachment_of(&content);
        let quote = content.quote.map(|(target, participant, text)| Quote {
            target: target.map(Into::into),
            sender: quote_sender(state, participant.as_deref()),
            text: text.into(),
        });
        let (text, mentions) = resolve_mentions(state, content.text, &content.mentions);
        stored.push(StoredMessage {
            chat: chat.clone(),
            sender_name: push_name.clone(),
            keys: content.keys,
            thumb: content.thumb,
            expires,
            message: Message {
                id: 0,
                wire_id: Some(id.into()),
                sender: if from_me {
                    Sender::Me
                } else {
                    Sender::Contact(push_name.into())
                },
                sender_jid: sender_jid.map(Into::into),
                sent_at: local_time(ts),
                text: text.into(),
                media: content.media,
                link: content.link,
                quote,
                delivery: if from_me { delivery } else { Delivery::Read },
                attachment,
                edited: false,
                revoked: false,
                reactions: Vec::new(),
                mentions,
                starred: false,
            },
        });
    }
    let unread = state.unread_after_history(&chat, conversation.unread_count);
    keep(db::save_chat(
        &state.db,
        &ChatPatch {
            jid: chat.clone(),
            name,
            group,
            pinned: conversation.pinned.map(|p| p > 0),
            muted,
            unread,
            last_ts,
            archived: conversation.archived,
            muted_until,
        },
    ));
    if let Some(seconds) = conversation.ephemeral_expiration {
        keep(db::set_chat_timer(&state.db, &chat, seconds));
    }
    keep(db::save_messages(&mut state.db, &stored));
    let written = 1 + stored.len() + later.len();
    for change in later {
        match change {
            Parsed::Edit { target, text } => {
                keep(db::apply_edit(&state.db, &chat, &target, &text));
            }
            Parsed::Revoke { target } => {
                keep(db::apply_revoke(&state.db, &chat, &target, crate::plus::current().keep_deleted));
            }
            _ => {}
        }
    }
    written
}

fn history_actor(state: &State, chat: &str, group: bool, key: Option<&wa::MessageKey>) -> String {
    let Some(key) = key else {
        return chat.to_string();
    };
    if key.from_me.unwrap_or(false) {
        return "me".to_string();
    }
    let raw = if group { key.participant.clone() } else { Some(chat.to_string()) };
    raw.and_then(|raw| raw.parse::<Jid>().ok())
        .map(|jid| normalize(&state.aliases, &jid))
        .unwrap_or_else(|| chat.to_string())
}

struct PollDraft {
    question: String,
    options: Vec<String>,
    selectable: u32,
    secret: Option<Vec<u8>>,
}

struct Content {
    poll: Option<PollDraft>,
    text: String,
    mentions: Vec<String>,
    media: Media,
    link: Option<LinkPreview>,
    quote: Option<(Option<String>, Option<String>, String)>,
    keys: Option<MediaKeys>,
    thumb: Option<Vec<u8>>,
    width: u32,
    height: u32,
    timer: u32,
}

enum Parsed {
    Content(Content),
    Reaction { target: String, emoji: String },
    PollVote { poll_id: String, payload: Vec<u8>, iv: Vec<u8> },
    Edit { target: String, text: String },
    Revoke { target: String },
    Timer { seconds: u32 },
    Skip,
    Pin { target: String, seconds: u32 },
}

pub(crate) fn size_label(bytes: Option<u64>) -> String {
    match bytes {
        Some(b) if b >= 1_048_576 => format!("{:.1} MB", b as f64 / 1_048_576.),
        Some(b) => format!("{} KB", (b / 1024).max(1)),
        None => String::new(),
    }
}

fn summary_text(message: &wa::Message) -> String {
    match parse(message) {
        Parsed::Content(content) if content.text.is_empty() => {
            content.media.summary().map(|s| s.to_string()).unwrap_or_default()
        }
        Parsed::Content(content) => content.text,
        _ => String::new(),
    }
}

fn keys(
    kind: &str,
    direct_path: &Option<String>,
    media_key: &Option<Vec<u8>>,
    sha: &Option<Vec<u8>>,
    enc: &Option<Vec<u8>>,
    len: Option<u64>,
    mime: &Option<String>,
) -> Option<MediaKeys> {
    Some(MediaKeys {
        direct_path: direct_path.clone()?,
        media_key: media_key.clone()?,
        sha: sha.clone()?,
        enc: enc.clone(),
        len: len.unwrap_or(0),
        kind: kind.to_string(),
        mime: mime.clone().unwrap_or_default(),
    })
}

fn view_once_label(media: &Media) -> &'static str {
    match media {
        Media::Photo => "View once photo",
        Media::Video { .. } => "View once video",
        Media::Voice(_) => "View once voice message",
        _ => "View once message",
    }
}

fn parse(message: &wa::Message) -> Parsed {
    let base = message.get_base_message();
    if let Some(protocol) = base.protocol_message.as_option() {
        if protocol.r#type.map(|kind| kind as i32) == Some(3) {
            return Parsed::Timer {
                seconds: protocol.ephemeral_expiration.unwrap_or(0),
            };
        }
        let target = protocol.key.as_option().and_then(|key| key.id.clone());
        let Some(target) = target else {
            return Parsed::Skip;
        };
        return match protocol.r#type.map(|kind| kind as i32) {
            Some(0) => Parsed::Revoke { target },
            Some(14) => match protocol.edited_message.as_option() {
                Some(edited) => Parsed::Edit {
                    target,
                    text: summary_text(edited),
                },
                None => Parsed::Skip,
            },
            _ => Parsed::Skip,
        };
    }
    if let Some(reaction) = base.reaction_message.as_option() {
        let target = reaction.key.as_option().and_then(|key| key.id.clone());
        return match target {
            Some(target) => Parsed::Reaction {
                target,
                emoji: reaction.text.clone().unwrap_or_default(),
            },
            None => Parsed::Skip,
        };
    }
    if let Some(update) = base.poll_update_message.as_option() {
        let poll_id = update.poll_creation_message_key.as_option().and_then(|key| key.id.clone());
        let vote = update.vote.as_option();
        return match (poll_id, vote.and_then(|v| v.enc_payload.clone()), vote.and_then(|v| v.enc_iv.clone())) {
            (Some(poll_id), Some(payload), Some(iv)) => Parsed::PollVote { poll_id, payload, iv },
            _ => Parsed::Skip,
        };
    }
    if let Some((target, seconds)) = read_pin(message, None) {
        return Parsed::Pin { target, seconds };
    }
    let secret = message
        .message_context_info
        .as_option()
        .and_then(|context| context.message_secret.clone());
    let mut poll = None;
    let mut text = base.text_content().unwrap_or_default().to_string();
    let mut content_keys = None;
    let mut thumb = None;
    let mut width = 0;
    let mut height = 0;
    let caption = |value: &Option<String>| value.clone().unwrap_or_default();
    let mut media = if let Some(image) = base.image_message.as_option() {
        if text.is_empty() {
            text = caption(&image.caption);
        }
        content_keys = keys("image", &image.direct_path, &image.media_key, &image.file_sha256, &image.file_enc_sha256, image.file_length, &image.mimetype);
        thumb = image.jpeg_thumbnail.clone();
        width = image.width.unwrap_or(0);
        height = image.height.unwrap_or(0);
        Media::Photo
    } else if let Some(video) = base.video_message.as_option() {
        if text.is_empty() {
            text = caption(&video.caption);
        }
        content_keys = keys("video", &video.direct_path, &video.media_key, &video.file_sha256, &video.file_enc_sha256, video.file_length, &video.mimetype);
        thumb = video.jpeg_thumbnail.clone();
        width = video.width.unwrap_or(0);
        height = video.height.unwrap_or(0);
        Media::Video {
            seconds: video.seconds.unwrap_or(0),
            gif: video.gif_playback.unwrap_or(false),
        }
    } else if let Some(audio) = base.audio_message.as_option() {
        content_keys = keys("audio", &audio.direct_path, &audio.media_key, &audio.file_sha256, &audio.file_enc_sha256, audio.file_length, &audio.mimetype);
        let seconds = audio.seconds.unwrap_or(0);
        if audio.ptt.unwrap_or(false) {
            Media::Voice(VoiceNote {
                seconds,
                waveform: audio.waveform.clone().unwrap_or_default().into(),
            })
        } else {
            let name = match crate::files::extension_for(audio.mimetype.as_deref().unwrap_or_default()) {
                Some(extension) => format!("Audio.{extension}"),
                None => "Audio".to_string(),
            };
            Media::File(crate::audio::shown(&name, seconds))
        }
    } else if let Some(document) = base.document_message.as_option() {
        if text.is_empty() {
            text = caption(&document.caption);
        }
        content_keys = keys("document", &document.direct_path, &document.media_key, &document.file_sha256, &document.file_enc_sha256, document.file_length, &document.mimetype);
        let name = document
            .file_name
            .clone()
            .or_else(|| document.title.clone())
            .unwrap_or_else(|| "Document".to_string());
        Media::File(FileInfo {
            name: name.into(),
            meta: size_label(document.file_length).into(),
        })
    } else if let Some(location) = base.location_message.as_option() {
        let lat = location.degrees_latitude.unwrap_or(0.);
        let lng = location.degrees_longitude.unwrap_or(0.);
        if location.is_live == Some(true) {
            Media::LiveLocation(LiveLocation { lat, lng, until: None, stopped: false })
        } else {
            Media::Location { lat, lng }
        }
    } else if let Some(location) = base.live_location_message.as_option() {
        Media::LiveLocation(LiveLocation {
            lat: location.degrees_latitude.unwrap_or(0.),
            lng: location.degrees_longitude.unwrap_or(0.),
            until: None,
            stopped: false,
        })
    } else if let Some(sticker) = base.sticker_message.as_option() {
        content_keys = keys("sticker", &sticker.direct_path, &sticker.media_key, &sticker.file_sha256, &sticker.file_enc_sha256, sticker.file_length, &sticker.mimetype);
        width = sticker.width.unwrap_or(0);
        height = sticker.height.unwrap_or(0);
        Media::Sticker
    } else if let Some(contact) = base.contact_message.as_option() {
        Media::contacts(vec![shared_contact(contact)])
    } else if let Some(list) = base.contacts_array_message.as_option().filter(|list| !list.contacts.is_empty()) {
        Media::contacts(list.contacts.iter().map(shared_contact).collect())
    } else if let Some(created) = base
        .poll_creation_message
        .as_option()
        .or_else(|| base.poll_creation_message_v2.as_option())
        .or_else(|| base.poll_creation_message_v3.as_option())
    {
        let question = created.name.clone().unwrap_or_default();
        let options: Vec<String> = created
            .options
            .iter()
            .filter_map(|option| option.option_name.clone())
            .collect();
        poll = Some(PollDraft {
            question: question.clone(),
            options: options.clone(),
            selectable: created.selectable_options_count.unwrap_or(1),
            secret: secret.clone(),
        });
        Media::Poll(PollInfo {
            question: question.into(),
            options: options
                .into_iter()
                .map(|name| PollOption {
                    name: name.into(),
                    votes: 0,
                    mine: false,
                })
                .collect(),
            multiple: created.selectable_options_count.unwrap_or(1) != 1,
        })
    } else {
        Media::None
    };
    if text.is_empty() && matches!(media, Media::None) && !message.is_view_once() {
        if !needs_placeholder(message) {
            return Parsed::Skip;
        }
        media = Media::Unsupported;
    }
    let mut link = None;
    let mut quote = None;
    if let Some(extended) = base.extended_text_message.as_option() {
        if let Some(title) = extended.title.clone().filter(|t| !t.is_empty()) {
            let url = extended.matched_text.clone().unwrap_or_default();
            let domain = url
                .split("//")
                .nth(1)
                .unwrap_or(&url)
                .split('/')
                .next()
                .unwrap_or_default()
                .trim_start_matches("www.")
                .to_string();
            link = Some(LinkPreview {
                title: title.into(),
                description: extended.description.clone().unwrap_or_default().into(),
                domain: domain.into(),
                thumb: None,
            });
        }
        if let Some(context) = extended.context_info.as_option()
            && let Some(quoted) = context.quoted_message.as_option()
        {
            quote = Some((
                context.stanza_id.clone(),
                context.participant.clone(),
                summary_text(quoted),
            ));
        }
    }
    if message.is_view_once() {
        text.clear();
        link = None;
        content_keys = None;
        thumb = None;
        (width, height) = (0, 0);
        media = Media::ViewOnce(view_once_label(&media).into());
    }
    Parsed::Content(Content {
        poll,
        text,
        mentions: match media {
            Media::ViewOnce(_) => Vec::new(),
            _ => message.context_info().map(|context| context.mentioned_jid.clone()).unwrap_or_default(),
        },
        media,
        link,
        quote,
        keys: content_keys,
        thumb,
        width,
        height,
        timer: base.get_ephemeral_expiration().unwrap_or(0),
    })
}

async fn send_card(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    chat: &str,
    media: Media,
    sent_at: i64,
) -> Option<String> {
    let jid = chat.parse::<Jid>().ok()?;
    let mut secret = [0; 32];
    getrandom::fill(&mut secret)
        .map_err(|error| log::error!("could not create a message key: {error}"))
        .ok()?;
    let mut message = card_message(&media, &secret)?;
    with_chat_timer(state, chat, &mut message);
    let sent = client
        .send_message(jid, message)
        .await
        .map_err(|error| log::error!("send failed: {error}"))
        .ok()?;
    let id = sent.message_id.to_string();
    let saved = save_own_poll(state, chat, &id, &media, &secret)
        .and_then(|()| record_sent(state, chat, outgoing(&id, sent_at, SharedString::default(), media, None), None, None, sent_at));
    if let Err(error) = saved {
        report(inbound, format!("Message sent but could not be saved locally: {error}")).await;
    }
    Some(id)
}

fn save_own_poll(state: &Shared, chat: &str, id: &str, media: &Media, secret: &[u8; 32]) -> Result<(), String> {
    let Media::Poll(poll) = media else {
        return Ok(());
    };
    let creator = state.with(|state| state.me.clone());
    let stored = db::StoredPoll {
        question: poll.question.to_string(),
        options: poll.options.iter().map(|option| option.name.to_string()).collect(),
        selectable: selectable(poll),
        secret: Some(secret.to_vec()),
        creator,
    };
    store_locally(state, |db| db::save_poll(db, chat, id, &stored))
}

fn add_link_preview(message: &mut wa::Message, text: &str, link: &LinkPreview) {
    let Some(address) = crate::link_preview::first_link(text) else {
        return;
    };
    message.conversation = None;
    let extended = message.extended_text_message.get_or_insert_default();
    extended.text = Some(text.to_string());
    extended.matched_text = Some(address.to_string());
    extended.title = Some(link.title.to_string());
    extended.description = (!link.description.is_empty()).then(|| link.description.to_string());
    extended.jpeg_thumbnail = link.thumb.as_ref().map(|thumb| thumb.bytes.clone());
}

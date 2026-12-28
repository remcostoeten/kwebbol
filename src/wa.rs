mod serving;
mod outbound;
mod history;
mod live;
mod cache;
use serving::{announce_presence, serve_commands};
use outbound::{add_link_preview, deliver_file, forwarded_context, outgoing, quote_context, react, record_sent, reply_message, send_card, stored_quote, target_ref, vote, with_chat_timer};
use history::save_history;
use live::{attachment_of, handle, mark_read_quietly, name_group, quote_sender, record_vote};
use cache::{download, ensure_private_cache_dir, fetch_avatar, fetch_avatars, picture_changed, reupload};
pub use cache::{media_dir, mime_for};
pub(crate) use cache::photo_preview;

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
use crate::cards::{card_message, selectable};
use crate::connection::{Failure, failure, link_code_problem};
use crate::incoming::{Content, Parsed, parse, size_label};
use crate::db::{self, ChatPatch, MediaKeys, NameRank, StoredMessage};
use crate::marked::{PinChange, PinFor, note_pin, note_star, pins_in_history, save_pin, set_star};
use crate::mentions::{show_names, user_of, wire_text};
use crate::mute::{is_muted, mute_end};
use crate::model::{
    Attachment, Delivery, FileInfo, LinkPreview, Media, Member, Mention, Message, MessageId, Quote, Sender,
    Transfer, VoiceNote, local_time, phone_label, thumbnail,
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

async fn report(inbound: &ChannelSender<Inbound>, message: String) {
    log::error!("{message}");
    inbound.send(Inbound::Error(message)).await.ok();
}

fn store_locally(state: &Shared, change: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> Result<(), String> {
    state.with(|state| change(&state.db)).map_err(|error| error.to_string())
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

pub struct Change {
    pub chat: String,
    pub wire_id: String,
    pub text: Option<String>,
    pub revoked: bool,
}

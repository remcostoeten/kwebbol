mod schema;
mod rows;
mod lookup;
mod erasing;
mod attached;
use schema::{SEARCH_REMOVED, migrate};
use rows::{media_columns, media_from, message_from_row, message_from_row_at};
pub use lookup::{count_messages, index_messages, load_searches, oldest_day, search_all_messages, search_messages, store_searches};
pub use erasing::{clear_chat, delete_chat, delete_message, keep_expired, newest_row, removal_cutoff, remove_expired};
use attached::{hydrate_messages, placeholders};
pub use attached::{poll, save_poll, save_reaction, save_vote};

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::NaiveDate;
use gpui_kit::SharedString;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{
    Connection, ErrorCode, InterruptHandle, OptionalExtension, Transaction, TransactionBehavior, params,
    params_from_iter,
};

use std::collections::{HashMap, HashSet};

use whatsapp_rust::wacore::poll::compute_option_hash;

use crate::mentions::{decode_mentions, encode_mentions};
use crate::model::{
    Attachment, Chat, Delivery, FileInfo, LinkPreview, LiveLocation, Media, Message, PollInfo, PollOption, Quote,
    Reaction, Sender, SharedContact, Transfer, VoiceNote, initials, local_time, phone_label, thumbnail, tint_for,
    unix_seconds,
};
use crate::mute::is_muted;
use crate::search::{Query, Sort, Sql, fold};
use crate::search_index;

const CONNECTION_SETUP: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
";
const READER_SETUP: &str = "PRAGMA cache_size = -8000; PRAGMA temp_store = MEMORY;";
const SPARE_READERS: usize = 4;

const NEARBY: usize = 3000;
const SEARCH_ROW: &str = "(s.rowid & 1073741823)";

pub const THREAD_LIMIT: i64 = 400;
pub const FIRST_PAGE: i64 = 150;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NameRank {
    PushName = 1,
    Contact = 2,
}

pub struct ChatPatch {
    pub jid: String,
    pub name: Option<String>,
    pub group: bool,
    pub pinned: Option<bool>,
    pub muted: Option<bool>,
    pub unread: Option<u32>,
    pub last_ts: Option<i64>,
    pub archived: Option<bool>,
    pub muted_until: Option<i64>,
}

#[derive(Clone)]
pub struct MediaKeys {
    pub direct_path: String,
    pub media_key: Vec<u8>,
    pub sha: Vec<u8>,
    pub enc: Option<Vec<u8>>,
    pub len: u64,
    pub kind: String,
    pub mime: String,
}

pub struct StoredMessage {
    pub chat: String,
    pub sender_name: String,
    pub message: Message,
    pub keys: Option<MediaKeys>,
    pub thumb: Option<Vec<u8>>,
    pub expires: i64,
}

pub struct Expired {
    pub chat: String,
    pub wire_id: String,
    pub file: Option<String>,
}

pub struct StoredKey {
    pub wire_id: String,
    pub sender: String,
    pub from_me: bool,
    pub ts: i64,
}

pub struct Removed {
    pub wire_ids: Vec<String>,
    pub files: Vec<String>,
    pub gone: bool,
}

/**
 * @name data_dir
 * @description The folder holding the session and message databases.
 *
 * @example
 * let path = data_dir().join("messages.db");
 */
pub fn data_dir() -> PathBuf {
    crate::folders::data_folder()
}

/**
 * @name open
 * @description Opens the message database, creating the folder and schema when missing.
 *
 * @example
 * let db = open(&data_dir().join("messages.db"))?;
 */
pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    prepare_private_path(path)?;
    let db = Connection::open(path)?;
    prepare(&db, path)?;
    Ok(db)
}

pub fn open_secure(path: &Path, key: &[u8; 32]) -> rusqlite::Result<Connection> {
    let db = crate::security::open_protected(path, key).map_err(sqlite_open_error)?;
    prepare(&db, path)?;
    Ok(db)
}

fn prepare(db: &Connection, path: &Path) -> rusqlite::Result<()> {
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(CONNECTION_SETUP)?;
    add_fold(db)?;
    migrate(db)?;
    secure_sidecars(path)
}

fn add_fold(db: &Connection) -> rusqlite::Result<()> {
    db.create_scalar_function(
        "fold",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |context| {
            Ok(match context.get_raw(0) {
                ValueRef::Text(text) => Some(fold(&String::from_utf8_lossy(text))),
                _ => None,
            })
        },
    )
}

/**
 * @name follow_media_folder
 * @description Points stored photos, files and profile pictures at the folder they were moved to. Runs once per move.
 *
 * @example
 * follow_media_folder(&db, Path::new("/home/me/.cache/old"), Path::new("/home/me/.cache/new"))?;
 */
pub fn follow_media_folder(db: &Connection, old: &Path, new: &Path) -> rusqlite::Result<()> {
    let (old, new) = (format!("{}/", old.display()), format!("{}/", new.display()));
    if meta(db, "media_folder").as_deref() == Some(new.as_str()) {
        return Ok(());
    }
    for (table, column) in [("messages", "local_path"), ("chats", "avatar"), ("stickers", "local_path")] {
        db.execute(
            &format!(
                "UPDATE {table} SET {column} = ?2 || substr({column}, length(?1) + 1)
                 WHERE substr({column}, 1, length(?1)) = ?1"
            ),
            params![old, new],
        )?;
    }
    set_meta(db, "media_folder", &new)
}

/**
 * @name open_reader
 * @description Opens an existing message database for background read operations.
 *
 * @example
 * let db = open_reader(&data_dir().join("messages.db"))?;
 */
pub fn open_reader(path: &Path) -> rusqlite::Result<Connection> {
    let key = crate::security::data_key().map_err(sqlite_open_error)?;
    let db = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.execute_batch(&format!("PRAGMA key = \"{}\";", crate::security::sqlcipher_key(&key)))?;
    db.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(READER_SETUP)?;
    add_fold(&db)?;
    Ok(db)
}

#[derive(Default)]
struct Running {
    cancelled: bool,
    connection: Option<InterruptHandle>,
}

#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<Running>>);

impl Cancel {
    /**
     * @name cancel
     * @description Interrupts the read that uses this, or keeps it from starting.
     *
     * @example
     * previous_search.cancel();
     */
    pub fn cancel(&self) {
        let mut running = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        running.cancelled = true;
        if let Some(connection) = &running.connection {
            connection.interrupt();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).cancelled
    }

    fn follow(&self, connection: Option<&Connection>) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).connection =
            connection.map(Connection::get_interrupt_handle);
    }
}

static READERS: Mutex<Vec<(PathBuf, Connection)>> = Mutex::new(Vec::new());

fn take_reader(path: &Path) -> Result<Connection, String> {
    let spare = {
        let mut readers = READERS.lock().unwrap_or_else(PoisonError::into_inner);
        let found = readers.iter().position(|(opened, _)| opened == path);
        found.map(|ix| readers.swap_remove(ix).1)
    };
    match spare {
        Some(db) => Ok(db),
        None => open_reader(path).map_err(|error| error.to_string()),
    }
}

fn keep_reader(path: &Path, db: Connection) {
    let mut readers = READERS.lock().unwrap_or_else(PoisonError::into_inner);
    if readers.len() < SPARE_READERS {
        readers.push((path.to_path_buf(), db));
    }
}

/**
 * @name read
 * @description Runs a background read on a connection that stays open for the next one.
 *
 * @example
 * let chats = read(&path, |db| load_chats(db))?;
 */
pub fn read<T>(path: &Path, query: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
    let db = take_reader(path)?;
    let result = query(&db).map_err(|error| error.to_string())?;
    keep_reader(path, db);
    Ok(result)
}

/**
 * @name read_until_cancelled
 * @description Does the same as read, but gives nothing when the read was cancelled before it was done.
 *
 * @example
 * let found = read_until_cancelled(&path, &cancel, |db| count_messages(db, &query, today()))?;
 */
pub fn read_until_cancelled<T>(
    path: &Path,
    cancel: &Cancel,
    query: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> Result<Option<T>, String> {
    if cancel.is_cancelled() {
        return Ok(None);
    }
    let db = take_reader(path)?;
    cancel.follow(Some(&db));
    let result = if cancel.is_cancelled() { Ok(None) } else { query(&db).map(Some) };
    cancel.follow(None);
    let result = match result {
        Err(error) if error.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) => Ok(None),
        other => other.map_err(|error| error.to_string()),
    }?;
    keep_reader(path, db);
    Ok(result)
}

fn prepare_private_path(path: &Path) -> rusqlite::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(sqlite_open_error)?;
        set_private_permissions(parent, true).map_err(sqlite_open_error)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(sqlite_open_error)?;
    set_private_permissions(path, false).map_err(sqlite_open_error)
}

fn secure_sidecars(path: &Path) -> rusqlite::Result<()> {
    set_private_permissions(path, false).map_err(sqlite_open_error)?;
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar = PathBuf::from(sidecar);
        if sidecar.exists() {
            set_private_permissions(&sidecar, false).map_err(sqlite_open_error)?;
        }
    }
    Ok(())
}

fn set_private_permissions(path: &Path, directory: bool) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
        )?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, directory);
    }
    Ok(())
}

fn sqlite_open_error(error: std::io::Error) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
        Some(error.to_string()),
    )
}

pub fn is_linked(db: &Connection) -> bool {
    meta(db, "linked").as_deref() == Some("1")
}

pub fn meta(db: &Connection, key: &str) -> Option<String> {
    db.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

pub fn set_meta(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn clear_account(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(
        "DROP TRIGGER IF EXISTS search_removed;
         INSERT INTO message_search (message_search) VALUES ('delete-all');
         DELETE FROM search_queue; DELETE FROM searches;
         DELETE FROM messages; DELETE FROM chats; DELETE FROM names; DELETE FROM aliases;
         DELETE FROM reactions; DELETE FROM polls; DELETE FROM poll_votes; DELETE FROM meta;
         DELETE FROM stars; DELETE FROM pins; DELETE FROM unsent_marks; DELETE FROM unsent_receipts;
         DELETE FROM receipts; DELETE FROM drafts; DELETE FROM stickers;",
    )?;
    tx.execute_batch(SEARCH_REMOVED)?;
    tx.commit()
}

pub fn load_aliases(db: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.prepare("SELECT lid, pn FROM aliases")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

pub fn save_alias(db: &Connection, lid: &str, pn: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO aliases (lid, pn) VALUES (?1, ?2) ON CONFLICT(lid) DO UPDATE SET pn = excluded.pn",
        params![lid, pn],
    )?;
    Ok(())
}

pub fn save_name(db: &Connection, jid: &str, name: &str, rank: NameRank) -> rusqlite::Result<()> {
    if name.trim().is_empty() {
        return Ok(());
    }
    db.execute(
        "INSERT INTO names (jid, name, rank) VALUES (?1, ?2, ?3)
         ON CONFLICT(jid) DO UPDATE SET name = excluded.name, rank = excluded.rank
         WHERE excluded.rank >= names.rank",
        params![jid, name.trim(), rank as i64],
    )?;
    Ok(())
}

/**
 * @name save_contact_name
 * @description Names a person as saved in your contacts, also on the chat with them.
 *
 * @example
 * save_contact_name(&db, "31612345678@s.whatsapp.net", "Lotte")?;
 */
pub fn save_contact_name(db: &Connection, jid: &str, name: &str) -> rusqlite::Result<()> {
    if name.trim().is_empty() {
        return Ok(());
    }
    save_name(db, jid, name, NameRank::Contact)?;
    db.execute(
        "UPDATE chats SET name = ?2 WHERE jid = ?1 AND is_group = 0",
        params![jid, name.trim()],
    )?;
    Ok(())
}

pub fn save_chat(db: &Connection, patch: &ChatPatch) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO chats (jid, name, is_group, pinned, muted, unread, last_ts, archived, muted_until)
         VALUES (?1, COALESCE(?2, ''), ?3, COALESCE(?4, 0), COALESCE(?5, 0), COALESCE(?6, 0), COALESCE(?7, 0), COALESCE(?8, 0), COALESCE(?9, 0))
         ON CONFLICT(jid) DO UPDATE SET
            name = CASE WHEN ?2 IS NOT NULL AND ?2 != '' THEN ?2 ELSE chats.name END,
            is_group = MAX(chats.is_group, excluded.is_group),
            pinned = COALESCE(?4, chats.pinned),
            muted = COALESCE(?5, chats.muted),
            unread = COALESCE(?6, chats.unread),
            last_ts = MAX(chats.last_ts, COALESCE(?7, 0)),
            archived = COALESCE(?8, chats.archived),
            muted_until = CASE WHEN ?5 IS NULL THEN chats.muted_until ELSE COALESCE(?9, 0) END",
        params![
            patch.jid,
            patch.name,
            patch.group,
            patch.pinned,
            patch.muted,
            patch.unread,
            patch.last_ts,
            patch.archived,
            patch.muted_until
        ],
    )?;
    Ok(())
}

/**
 * @name set_chat_timer
 * @description Saves the disappearing message timer of a chat in seconds, where 0 means off.
 *
 * @example
 * set_chat_timer(&db, "31612345678@s.whatsapp.net", 604_800)?;
 */
pub fn set_chat_timer(db: &Connection, jid: &str, seconds: u32) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO chats (jid, timer) VALUES (?1, ?2) ON CONFLICT(jid) DO UPDATE SET timer = excluded.timer",
        params![jid, seconds],
    )?;
    Ok(())
}

/**
 * @name chat_timer
 * @description The disappearing message timer of a chat in seconds, or 0 when it is off.
 *
 * @example
 * let seconds = chat_timer(&db, "31612345678@s.whatsapp.net");
 */
pub fn chat_timer(db: &Connection, jid: &str) -> u32 {
    db.query_row("SELECT timer FROM chats WHERE jid = ?1", [jid], |row| row.get(0))
        .optional()
        .ok()
        .flatten()
        .unwrap_or(0)
}

/**
 * @name expires_at
 * @description When a message with a disappearing timer is gone, in unix seconds, or 0 when it stays.
 *
 * @example
 * assert_eq!(expires_at(1_000, 86_400), 87_400);
 */
pub fn expires_at(sent: i64, timer: u32) -> i64 {
    if timer == 0 { 0 } else { sent + i64::from(timer) }
}

pub fn add_unread(db: &Connection, jid: &str, count: u32) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE chats SET unread = unread + ?2 WHERE jid = ?1",
        params![jid, count],
    )?;
    Ok(())
}

/**
 * @name keep_unsent_mark
 * @description Remembers that the phone has not heard yet that a chat was marked read or unread. The newest choice replaces the older one.
 *
 * @example
 * keep_unsent_mark(&db, "31612345678@s.whatsapp.net", true)?;
 */
pub fn keep_unsent_mark(db: &Connection, chat: &str, read: bool) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO unsent_marks (chat, as_read) VALUES (?1, ?2) ON CONFLICT(chat) DO UPDATE SET as_read = excluded.as_read",
        params![chat, read],
    )?;
    Ok(())
}

/**
 * @name drop_unsent_mark
 * @description Forgets the read or unread change waiting for a chat, because it arrived or the phone decided otherwise.
 *
 * @example
 * drop_unsent_mark(&db, "31612345678@s.whatsapp.net")?;
 */
pub fn drop_unsent_mark(db: &Connection, chat: &str) -> rusqlite::Result<()> {
    db.execute("DELETE FROM unsent_marks WHERE chat = ?1", [chat])?;
    Ok(())
}

/**
 * @name unsent_marks
 * @description The read and unread changes to send again, as chat and whether it was read. A change that no longer fits the chat, such as read after a newer message arrived, is forgotten.
 *
 * @example
 * for (chat, read) in unsent_marks(&db)? { send(chat, read); }
 */
pub fn unsent_marks(db: &Connection) -> rusqlite::Result<Vec<(String, bool)>> {
    db.execute(
        "DELETE FROM unsent_marks WHERE NOT EXISTS (
             SELECT 1 FROM chats c WHERE c.jid = unsent_marks.chat AND (c.unread = 0) = unsent_marks.as_read)",
        [],
    )?;
    let mut statement = db.prepare("SELECT chat, as_read FROM unsent_marks ORDER BY chat")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

#[derive(Debug, PartialEq, Eq)]
pub struct UnsentReceipts {
    pub chat: String,
    pub sender: Option<String>,
    pub ids: Vec<String>,
}

/**
 * @name keep_unsent_receipts
 * @description Remembers read receipts that could not be sent.
 *
 * @example
 * keep_unsent_receipts(&db, "31612345678@s.whatsapp.net", None, &["3EB0".to_string()])?;
 */
pub fn keep_unsent_receipts(db: &Connection, chat: &str, sender: Option<&str>, ids: &[String]) -> rusqlite::Result<()> {
    let mut insert = db.prepare("INSERT OR IGNORE INTO unsent_receipts (chat, wire_id, sender) VALUES (?1, ?2, ?3)")?;
    for id in ids {
        insert.execute(params![chat, id, sender.unwrap_or_default()])?;
    }
    Ok(())
}

/**
 * @name drop_unsent_receipts
 * @description Forgets read receipts that have been sent now.
 *
 * @example
 * drop_unsent_receipts(&db, &unsent.chat, &unsent.ids)?;
 */
pub fn drop_unsent_receipts(db: &Connection, chat: &str, ids: &[String]) -> rusqlite::Result<()> {
    let mut delete = db.prepare("DELETE FROM unsent_receipts WHERE chat = ?1 AND wire_id = ?2")?;
    for id in ids {
        delete.execute(params![chat, id])?;
    }
    Ok(())
}

/**
 * @name unsent_receipts
 * @description The read receipts to send again, grouped by chat and by who sent the messages.
 *
 * @example
 * for unsent in unsent_receipts(&db)? { send(&unsent.chat, &unsent.ids); }
 */
pub fn unsent_receipts(db: &Connection) -> rusqlite::Result<Vec<UnsentReceipts>> {
    let mut statement =
        db.prepare("SELECT chat, sender, wire_id FROM unsent_receipts ORDER BY chat, sender, wire_id")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut groups: Vec<UnsentReceipts> = Vec::new();
    for row in rows {
        let (chat, sender, id) = row?;
        let sender = Some(sender).filter(|sender| !sender.is_empty());
        match groups.last_mut() {
            Some(group) if group.chat == chat && group.sender == sender => group.ids.push(id),
            _ => groups.push(UnsentReceipts {
                chat,
                sender,
                ids: vec![id],
            }),
        }
    }
    Ok(groups)
}

/**
 * @name begin_batch
 * @description Starts a transaction that groups many small writes, such as one part of the history sync.
 *
 * @example
 * begin_batch(&db)?;
 * save_name(&db, jid, name, NameRank::PushName)?;
 * end_batch(&db)?;
 */
pub fn begin_batch(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch("BEGIN IMMEDIATE")
}

/**
 * @name end_batch
 * @description Commits the writes since begin_batch. Does nothing when SQLite already ended the transaction after a failure.
 *
 * @example
 * end_batch(&db)?;
 */
pub fn end_batch(db: &Connection) -> rusqlite::Result<()> {
    if db.is_autocommit() {
        return Ok(());
    }
    db.execute_batch("COMMIT").inspect_err(|_| {
        db.execute_batch("ROLLBACK").ok();
    })?;
    search_index::wake();
    Ok(())
}

pub fn save_messages(db: &mut Connection, messages: &[StoredMessage]) -> rusqlite::Result<()> {
    let tx = db.savepoint()?;
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO messages (chat, wire_id, sender, sender_name, from_me, ts, text, media, media_meta,
                quote_id, quote_sender, quote_text, link_title, link_desc, link_domain, delivery,
                dl_path, dl_key, dl_sha, dl_enc, dl_len, dl_kind, mime, width, height, thumb, local_path, expires, mentions)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29)
             ON CONFLICT(chat, wire_id) DO UPDATE SET
                text = CASE WHEN messages.edited = 1 OR messages.revoked = 1 THEN messages.text ELSE excluded.text END,
                mentions = CASE WHEN messages.edited = 1 OR messages.revoked = 1 THEN messages.mentions ELSE excluded.mentions END,
                delivery = MAX(messages.delivery, excluded.delivery),
                media_meta = CASE WHEN messages.media = 'location' AND excluded.media_meta LIKE '%,live,%,stopped'
                    THEN excluded.media_meta ELSE messages.media_meta END,
                dl_path = COALESCE(messages.dl_path, excluded.dl_path),
                dl_key = COALESCE(messages.dl_key, excluded.dl_key),
                dl_sha = COALESCE(messages.dl_sha, excluded.dl_sha),
                dl_enc = COALESCE(messages.dl_enc, excluded.dl_enc),
                dl_len = COALESCE(messages.dl_len, excluded.dl_len),
                dl_kind = COALESCE(messages.dl_kind, excluded.dl_kind),
                mime = COALESCE(messages.mime, excluded.mime),
                thumb = COALESCE(messages.thumb, excluded.thumb),
                local_path = COALESCE(messages.local_path, excluded.local_path),
                expires = CASE WHEN messages.expires < 0 THEN messages.expires ELSE MAX(messages.expires, excluded.expires) END",
        )?;
        for stored in messages {
            let message = &stored.message;
            let Some(wire_id) = message.wire_id.as_ref() else {
                continue;
            };
            let (media, media_meta) = media_columns(&message.media);
            let quote = message.quote.as_ref();
            let link = message.link.as_ref();
            let keys = stored.keys.as_ref();
            let attachment = message.attachment.as_ref();
            insert.execute(params![
                stored.chat,
                wire_id.as_ref(),
                message
                    .sender_jid
                    .as_ref()
                    .map(|jid| jid.to_string())
                    .unwrap_or_default(),
                stored.sender_name,
                message.sender.is_me(),
                unix_seconds(message.sent_at),
                message.text.as_ref(),
                media,
                media_meta,
                quote.and_then(|q| q.target.as_ref().map(|t| t.to_string())),
                quote.map(|q| match &q.sender {
                    Sender::Me => String::new(),
                    Sender::Contact(name) => name.to_string(),
                }),
                quote.map(|q| q.text.to_string()),
                link.map(|l| l.title.to_string()),
                link.map(|l| l.description.to_string()),
                link.map(|l| l.domain.to_string()),
                message.delivery.code(),
                keys.map(|k| k.direct_path.clone()),
                keys.map(|k| k.media_key.clone()),
                keys.map(|k| k.sha.clone()),
                keys.map(|k| k.enc.clone()),
                keys.map(|k| k.len as i64),
                keys.map(|k| k.kind.clone()),
                keys.map(|k| k.mime.clone()),
                attachment.map(|a| a.width).unwrap_or(0),
                attachment.map(|a| a.height).unwrap_or(0),
                stored.thumb.clone(),
                attachment.and_then(|a| a.path.as_ref().map(|p| p.to_string())),
                stored.expires,
                encode_mentions(&message.mentions),
            ])?;
        }
    }
    tx.commit()?;
    search_index::wake();
    Ok(())
}

/**
 * @name save_draft
 * @description Keeps the unsent text of a chat on this computer. Blank text removes it.
 *
 * @example
 * save_draft(&db, "31612345678@s.whatsapp.net", "See you at")?;
 */
pub fn save_draft(db: &Connection, chat: &str, text: &str) -> rusqlite::Result<()> {
    if text.trim().is_empty() {
        db.prepare_cached("DELETE FROM drafts WHERE chat = ?1")?
            .execute([chat])?;
    } else {
        db.prepare_cached(
            "INSERT INTO drafts (chat, text) VALUES (?1, ?2)
             ON CONFLICT(chat) DO UPDATE SET text = excluded.text",
        )?
        .execute(params![chat, text])?;
    }
    Ok(())
}

/**
 * @name load_drafts
 * @description The unsent text of every chat that has some, as pairs of chat and text.
 *
 * @example
 * let drafts = load_drafts(&db)?;
 */
pub fn load_drafts(db: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.prepare("SELECT chat, text FROM drafts")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

pub fn set_delivery(
    db: &Connection,
    chat: &str,
    wire_ids: &[String],
    delivery: Delivery,
) -> rusqlite::Result<()> {
    let mut update = db.prepare_cached(
        "UPDATE messages SET delivery = MAX(delivery, ?3) WHERE chat = ?1 AND wire_id = ?2 AND from_me = 1",
    )?;
    for id in wire_ids {
        update.execute(params![chat, id, delivery.code()])?;
    }
    Ok(())
}

pub fn set_flags(
    db: &Connection,
    jid: &str,
    pinned: bool,
    muted: bool,
    unread: u32,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE chats SET pinned = ?2, muted = ?3, unread = ?4 WHERE jid = ?1",
        params![jid, pinned, muted, unread],
    )?;
    Ok(())
}

const MESSAGE_COLUMNS: &str =
    "m.wire_id, m.sender, COALESCE(NULLIF(n.name, ''), NULLIF(m.sender_name, ''), ''),
    m.from_me, m.ts, m.text, m.media, m.media_meta, m.quote_id, m.quote_sender, m.quote_text,
    m.link_title, m.link_desc, m.link_domain, m.delivery,
    m.width, m.height, m.thumb, m.local_path, m.edited, m.revoked, m.dl_path IS NOT NULL, m.mentions,
    EXISTS (SELECT 1 FROM stars WHERE stars.chat = m.chat AND stars.wire_id = m.wire_id AND stars.starred = 1)";

/**
 * @name load_chats
 * @description Every chat with its display name, flags and last message, without the thread.
 *
 * @example
 * let chats = load_chats(&db)?;
 */
pub fn load_chats(db: &Connection) -> rusqlite::Result<Vec<Chat>> {
    let mut chats_query = db.prepare_cached(&format!(
        "SELECT c.jid, COALESCE(NULLIF(c.name, ''), chat_names.name, ''), c.is_group, c.pinned,
                c.muted, c.unread, c.archived, c.avatar, c.timer, c.muted_until, {MESSAGE_COLUMNS}
             FROM chats c
             LEFT JOIN names chat_names ON chat_names.jid = c.jid
             LEFT JOIN messages m ON m.rowid = (
                SELECT latest.rowid FROM messages latest
                WHERE latest.chat = c.jid ORDER BY latest.ts DESC, latest.rowid DESC LIMIT 1
             )
             LEFT JOIN names n ON n.jid = m.sender
             WHERE c.last_ts > 0 AND (m.rowid IS NOT NULL OR c.emptied = 1)"
    ))?;
    let rows = chats_query.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, bool>(2)?,
            row.get::<_, bool>(3)?,
            row.get::<_, bool>(4)?,
            row.get::<_, u32>(5)?,
            row.get::<_, bool>(6)?,
            row.get::<_, Option<String>>(7)?,
            row.get::<_, u32>(8)?,
            row.get::<_, i64>(9)?,
            row.get::<_, Option<String>>(10)?
                .map(|_| message_from_row_at(row, 10))
                .transpose()?,
        ))
    })?;
    let now = chrono::Local::now().timestamp();
    let mut chats = Vec::new();
    for row in rows {
        let (jid, name, group, pinned, muted, unread, archived, avatar, timer, muted_until, preview) = row?;
        let muted_until = (muted_until > 0).then_some(muted_until);
        let muted = is_muted(muted, muted_until, now);
        let name = if name.is_empty() {
            phone_label(&jid)
        } else {
            name
        };
        let status = if group {
            "Group".to_string()
        } else {
            phone_label(&jid)
        };
        chats.push(Chat {
            initials: initials(&name),
            tint: tint_for(&jid),
            id: jid.into(),
            name: name.into(),
            group,
            status: status.into(),
            pinned,
            muted,
            unread,
            typing: false,
            archived,
            avatar: avatar
                .filter(|path| Path::new(path).exists())
                .map(SharedString::from),
            presence: None,
            preview,
            messages: Vec::new(),
            loaded: false,
            timer,
            muted_until: muted_until.filter(|_| muted),
        });
    }
    Ok(chats)
}

/**
 * @name load_thread
 * @description The most recent messages of one chat, oldest first.
 *
 * @example
 * let messages = load_thread(&db, "31612345678@s.whatsapp.net")?;
 */
pub fn load_thread(db: &Connection, jid: &str, limit: i64) -> rusqlite::Result<Vec<Message>> {
    let mut query = db.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN names n ON n.jid = m.sender
         WHERE m.chat = ?1 ORDER BY m.ts DESC, m.rowid DESC LIMIT ?2"
    ))?;
    let rows = query.query_map(params![jid, limit], message_from_row)?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    messages.reverse();
    hydrate_messages(db, jid, &mut messages)?;
    Ok(messages)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SharedKind {
    Media,
    Files,
    Links,
}

/**
 * @name shared_in_chat
 * @description The photos and videos, the files, or the messages with a link in a chat, newest first. Deleted messages are left out.
 *
 * @example
 * let files = shared_in_chat(&db, "31612345678@s.whatsapp.net", SharedKind::Files, 20)?;
 */
pub fn shared_in_chat(db: &Connection, jid: &str, kind: SharedKind, limit: i64) -> rusqlite::Result<Vec<Message>> {
    let filter = match kind {
        SharedKind::Media => "m.media IN ('photo', 'video', 'gif')",
        SharedKind::Files => "m.media = 'file'",
        SharedKind::Links => "(m.text LIKE '%http://%' OR m.text LIKE '%https://%')",
    };
    let mut query = db.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN names n ON n.jid = m.sender
         WHERE m.chat = ?1 AND m.revoked = 0 AND {filter} ORDER BY m.ts DESC, m.rowid DESC LIMIT ?2"
    ))?;
    let rows = query.query_map(params![jid, limit], message_from_row)?;
    rows.collect()
}

/**
 * @name load_messages
 * @description Reloads selected stored messages and their reactions or poll state.
 *
 * @example
 * let messages = load_messages(&db, "31612345678@s.whatsapp.net", &["wire-id".into()])?;
 */
pub fn load_messages(
    db: &Connection,
    jid: &str,
    wire_ids: &[String],
) -> rusqlite::Result<Vec<Message>> {
    if wire_ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN names n ON n.jid = m.sender
         WHERE m.chat = ?1 AND m.wire_id IN ({}) ORDER BY m.ts, m.rowid",
        placeholders(wire_ids.len())
    );
    let mut query = db.prepare(&sql)?;
    let rows = query.query_map(
        params_from_iter(std::iter::once(jid).chain(wire_ids.iter().map(String::as_str))),
        message_from_row,
    )?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    hydrate_messages(db, jid, &mut messages)?;
    Ok(messages)
}

/**
 * @name load_thread_before
 * @description Loads the messages immediately older than a known message in one chat.
 *
 * @example
 * let messages = load_thread_before(&db, "31612345678@s.whatsapp.net", "wire-id", 400)?;
 */
pub fn load_thread_before(
    db: &Connection,
    jid: &str,
    wire_id: &str,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let anchor = db
        .query_row(
            "SELECT ts, rowid FROM messages WHERE chat = ?1 AND wire_id = ?2",
            params![jid, wire_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let Some((timestamp, rowid)) = anchor else {
        return Ok(Vec::new());
    };
    let mut query = db.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN names n ON n.jid = m.sender
         WHERE m.chat = ?1 AND (m.ts, m.rowid) < (?2, ?3)
         ORDER BY m.ts DESC, m.rowid DESC LIMIT ?4"
    ))?;
    let rows = query.query_map(params![jid, timestamp, rowid, limit], message_from_row)?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    messages.reverse();
    hydrate_messages(db, jid, &mut messages)?;
    Ok(messages)
}

/**
 * @name load_thread_after
 * @description Loads the messages immediately newer than a known message in one chat.
 *
 * @example
 * let messages = load_thread_after(&db, "31612345678@s.whatsapp.net", "wire-id", 400)?;
 */
pub fn load_thread_after(
    db: &Connection,
    jid: &str,
    wire_id: &str,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let anchor = db
        .query_row(
            "SELECT ts, rowid FROM messages WHERE chat = ?1 AND wire_id = ?2",
            params![jid, wire_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let Some((timestamp, rowid)) = anchor else {
        return Ok(Vec::new());
    };
    let mut query = db.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN names n ON n.jid = m.sender
         WHERE m.chat = ?1 AND (m.ts, m.rowid) > (?2, ?3)
         ORDER BY m.ts, m.rowid LIMIT ?4"
    ))?;
    let rows = query.query_map(params![jid, timestamp, rowid, limit], message_from_row)?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    hydrate_messages(db, jid, &mut messages)?;
    Ok(messages)
}

/**
 * @name load_thread_around
 * @description Loads a bounded page around one message in a chat.
 *
 * @example
 * let messages = load_thread_around(&db, "31612345678@s.whatsapp.net", "wire-id", 40, 40)?;
 */
pub fn load_thread_around(
    db: &Connection,
    jid: &str,
    wire_id: &str,
    before: i64,
    after: i64,
) -> rusqlite::Result<Vec<Message>> {
    let anchor = db
        .query_row(
            "SELECT ts, rowid FROM messages WHERE chat = ?1 AND wire_id = ?2",
            params![jid, wire_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let Some((timestamp, rowid)) = anchor else {
        return Ok(Vec::new());
    };
    let mut before_query = db.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN names n ON n.jid = m.sender
         WHERE m.chat = ?1 AND (m.ts, m.rowid) <= (?2, ?3)
         ORDER BY m.ts DESC, m.rowid DESC LIMIT ?4"
    ))?;
    let older =
        before_query.query_map(params![jid, timestamp, rowid, before + 1], message_from_row)?;
    let mut messages = older.collect::<rusqlite::Result<Vec<_>>>()?;
    messages.reverse();
    let mut after_query = db.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m LEFT JOIN names n ON n.jid = m.sender
         WHERE m.chat = ?1 AND (m.ts, m.rowid) > (?2, ?3)
         ORDER BY m.ts, m.rowid LIMIT ?4"
    ))?;
    let newer = after_query.query_map(params![jid, timestamp, rowid, after], message_from_row)?;
    messages.extend(newer.collect::<rusqlite::Result<Vec<_>>>()?);
    hydrate_messages(db, jid, &mut messages)?;
    Ok(messages)
}

pub struct FoundMessage {
    pub chat: String,
    pub wire_id: String,
    pub sender: Sender,
    pub ts: i64,
    pub text: String,
    pub media: Media,
    pub row: i64,
}

impl FoundMessage {
    fn place(&self) -> (i64, i64) {
        (self.ts, self.row)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Index,
    Waiting,
    WaitingNearby,
    All,
    Nearby,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredSearch {
    pub text: String,
    pub name: String,
    pub used: i64,
}

/**
 * @name load_contacts
 * @description Loads saved WhatsApp contact names and their ranking for in-memory searching.
 *
 * @example
 * let contacts = load_contacts(&db)?;
 */
pub fn load_contacts(db: &Connection) -> rusqlite::Result<Vec<(String, String, i64)>> {
    let mut statement =
        db.prepare_cached("SELECT jid, name, rank FROM names WHERE jid LIKE '%@s.whatsapp.net'")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    rows.collect()
}

pub struct StoredPoll {
    pub question: String,
    pub options: Vec<String>,
    pub selectable: u32,
    pub secret: Option<Vec<u8>>,
    pub creator: String,
}

pub fn message_origin(db: &Connection, chat: &str, wire_id: &str) -> Option<(String, bool)> {
    db.query_row(
        "SELECT sender, from_me FROM messages WHERE chat = ?1 AND wire_id = ?2",
        params![chat, wire_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .ok()
}

/**
 * @name last_received
 * @description The id and the time in unix seconds of the newest message in a chat that someone else sent.
 *
 * @example
 * let newest = last_received(&db, "31612345678@s.whatsapp.net");
 */
pub fn last_received(db: &Connection, chat: &str) -> Option<(String, i64)> {
    db.query_row(
        "SELECT wire_id, ts FROM messages WHERE chat = ?1 AND from_me = 0 ORDER BY ts DESC, rowid DESC LIMIT 1",
        [chat],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .ok()
}

/**
 * @name message_key
 * @description Who sent a stored message and when, which the phone needs to find it. Without an id, the newest message of the chat.
 *
 * @example
 * let newest = message_key(&db, "31612345678@s.whatsapp.net", None);
 */
pub fn message_key(db: &Connection, chat: &str, wire_id: Option<&str>) -> Option<StoredKey> {
    db.query_row(
        "SELECT wire_id, sender, from_me, ts FROM messages
         WHERE chat = ?1 AND media <> 'notice' AND (?2 IS NULL OR wire_id = ?2)
         ORDER BY ts DESC, rowid DESC LIMIT 1",
        params![chat, wire_id],
        |row| {
            Ok(StoredKey {
                wire_id: row.get(0)?,
                sender: row.get(1)?,
                from_me: row.get(2)?,
                ts: row.get(3)?,
            })
        },
    )
    .ok()
}

pub fn update_direct_path(
    db: &Connection,
    chat: &str,
    wire_id: &str,
    path: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE messages SET dl_path = ?3, dl_enc = NULL WHERE chat = ?1 AND wire_id = ?2",
        params![chat, wire_id, path],
    )?;
    Ok(())
}

/**
 * @name media_keys
 * @description The CDN location and decryption keys stored for one message's attachment.
 *
 * @example
 * let keys = media_keys(&db, chat, wire_id);
 */
pub fn media_keys(db: &Connection, chat: &str, wire_id: &str) -> Option<MediaKeys> {
    db.query_row(
        "SELECT dl_path, dl_key, dl_sha, dl_enc, dl_len, dl_kind, COALESCE(mime, '')
         FROM messages WHERE chat = ?1 AND wire_id = ?2 AND dl_path IS NOT NULL",
        params![chat, wire_id],
        |row| {
            Ok(MediaKeys {
                direct_path: row.get(0)?,
                media_key: row.get(1)?,
                sha: row.get(2)?,
                enc: row.get(3)?,
                len: row.get::<_, i64>(4)? as u64,
                kind: row.get(5)?,
                mime: row.get(6)?,
            })
        },
    )
    .ok()
}

pub fn set_local_path(
    db: &Connection,
    chat: &str,
    wire_id: &str,
    path: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE messages SET local_path = ?3 WHERE chat = ?1 AND wire_id = ?2",
        params![chat, wire_id, path],
    )?;
    Ok(())
}

pub fn apply_edit(db: &Connection, chat: &str, wire_id: &str, text: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE messages SET text = ?3, edited = 1,
            link_title = CASE WHEN instr(?3, link_domain) > 0 THEN link_title END
         WHERE chat = ?1 AND wire_id = ?2",
        params![chat, wire_id, text],
    )?;
    search_index::wake();
    Ok(())
}

/**
 * @name apply_revoke
 * @description Marks a message as deleted for everyone. Its text and media are removed, unless `keep` is set and someone else sent it.
 *
 * @example
 * apply_revoke(&db, "chat@s.whatsapp.net", "m2", false)?;
 */
pub fn apply_revoke(db: &Connection, chat: &str, wire_id: &str, keep: bool) -> rusqlite::Result<()> {
    if keep {
        db.execute(
            "UPDATE messages SET revoked = 1 WHERE chat = ?1 AND wire_id = ?2 AND from_me = 0",
            params![chat, wire_id],
        )?;
    }
    db.execute(
        "UPDATE messages SET text = '', media = '', media_meta = '', link_title = NULL, quote_text = NULL,
            dl_path = NULL, thumb = NULL, local_path = NULL, revoked = 1
         WHERE chat = ?1 AND wire_id = ?2 AND (from_me = 1 OR ?3 = 0)",
        params![chat, wire_id, keep],
    )?;
    crate::marked::forget(db, chat, wire_id)
}

pub fn set_archived(db: &Connection, jid: &str, archived: bool) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE chats SET archived = ?2 WHERE jid = ?1",
        params![jid, archived],
    )?;
    Ok(())
}

pub fn avatars_due(db: &Connection, now: i64) -> Vec<String> {
    let Ok(mut query) = db.prepare(
        "SELECT jid FROM chats WHERE last_ts > 0 AND avatar_checked < ?1 ORDER BY last_ts DESC LIMIT 80",
    ) else {
        return Vec::new();
    };
    query
        .query_map([now - 86_400], |row| row.get(0))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

pub fn set_avatar(
    db: &Connection,
    jid: &str,
    path: Option<&str>,
    now: i64,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE chats SET avatar = COALESCE(?2, avatar), avatar_checked = ?3 WHERE jid = ?1",
        params![jid, path, now],
    )?;
    Ok(())
}

/**
 * @name replace_avatar
 * @description Saves the new profile picture of a chat, or that it has none, and returns the file it no longer uses.
 *
 * @example
 * let unused = replace_avatar(&db, "31612345678@s.whatsapp.net", None, now)?;
 */
pub fn replace_avatar(
    db: &Connection,
    jid: &str,
    path: Option<&str>,
    now: i64,
) -> rusqlite::Result<Option<String>> {
    let old: Option<String> = db
        .query_row("SELECT avatar FROM chats WHERE jid = ?1", [jid], |row| {
            row.get::<_, Option<String>>(0)
        })
        .optional()?
        .flatten();
    db.execute(
        "UPDATE chats SET avatar = ?2, avatar_checked = ?3 WHERE jid = ?1",
        params![jid, path, now],
    )?;
    Ok(old.filter(|old| Some(old.as_str()) != path))
}

pub fn oldest_message(db: &Connection, chat: &str) -> Option<(String, bool, i64)> {
    db.query_row(
        "SELECT wire_id, from_me, ts FROM messages WHERE chat = ?1 AND media <> 'notice'
         ORDER BY ts ASC, rowid ASC LIMIT 1",
        [chat],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .ok()
}

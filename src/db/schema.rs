use super::*;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS chats (
    jid TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT '',
    is_group INTEGER NOT NULL DEFAULT 0,
    pinned INTEGER NOT NULL DEFAULT 0,
    muted INTEGER NOT NULL DEFAULT 0,
    unread INTEGER NOT NULL DEFAULT 0,
    last_ts INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS messages (
    chat TEXT NOT NULL,
    wire_id TEXT NOT NULL,
    sender TEXT NOT NULL DEFAULT '',
    sender_name TEXT NOT NULL DEFAULT '',
    from_me INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    text TEXT NOT NULL DEFAULT '',
    media TEXT NOT NULL DEFAULT '',
    media_meta TEXT NOT NULL DEFAULT '',
    quote_id TEXT,
    quote_sender TEXT,
    quote_text TEXT,
    link_title TEXT,
    link_desc TEXT,
    link_domain TEXT,
    delivery INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (chat, wire_id)
);
CREATE INDEX IF NOT EXISTS messages_by_time ON messages (chat, ts);
CREATE TABLE IF NOT EXISTS names (jid TEXT PRIMARY KEY, name TEXT NOT NULL, rank INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS aliases (lid TEXT PRIMARY KEY, pn TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS reactions (
    chat TEXT NOT NULL, target TEXT NOT NULL, sender TEXT NOT NULL, emoji TEXT NOT NULL,
    PRIMARY KEY (chat, target, sender)
);
CREATE TABLE IF NOT EXISTS polls (
    chat TEXT NOT NULL, wire_id TEXT NOT NULL, question TEXT NOT NULL, options TEXT NOT NULL,
    selectable INTEGER NOT NULL DEFAULT 1, secret BLOB, creator TEXT NOT NULL,
    PRIMARY KEY (chat, wire_id)
);
CREATE TABLE IF NOT EXISTS poll_votes (
    chat TEXT NOT NULL, poll_id TEXT NOT NULL, voter TEXT NOT NULL, hashes BLOB NOT NULL,
    PRIMARY KEY (chat, poll_id, voter)
);
CREATE INDEX IF NOT EXISTS messages_by_date ON messages (ts);
CREATE TABLE IF NOT EXISTS searches (
    text TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', used INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS search_queue (message INTEGER PRIMARY KEY);
CREATE VIRTUAL TABLE IF NOT EXISTS message_search USING fts5 (
    text, content='', contentless_delete=1, tokenize='trigram case_sensitive 1'
);
CREATE TRIGGER IF NOT EXISTS search_added AFTER INSERT ON messages WHEN new.text <> '' BEGIN
    INSERT OR IGNORE INTO search_queue (message) VALUES (new.rowid);
END;
CREATE TRIGGER IF NOT EXISTS search_changed AFTER UPDATE OF text, ts ON messages
WHEN old.text <> new.text OR old.ts <> new.ts BEGIN
    DELETE FROM message_search WHERE rowid = (old.ts << 30) | old.rowid;
    DELETE FROM search_queue WHERE message = old.rowid;
    INSERT INTO search_queue (message) SELECT new.rowid WHERE new.text <> '';
END;
CREATE TABLE IF NOT EXISTS stars (
    chat TEXT NOT NULL, wire_id TEXT NOT NULL, starred INTEGER NOT NULL, PRIMARY KEY (chat, wire_id)
);
CREATE TABLE IF NOT EXISTS pins (
    chat TEXT NOT NULL, wire_id TEXT NOT NULL, pinned_at INTEGER NOT NULL, ends INTEGER NOT NULL,
    PRIMARY KEY (chat, wire_id)
);
CREATE TABLE IF NOT EXISTS unsent_marks (chat TEXT PRIMARY KEY, as_read INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS unsent_receipts (
    chat TEXT NOT NULL, wire_id TEXT NOT NULL, sender TEXT NOT NULL DEFAULT '', PRIMARY KEY (chat, wire_id)
);
CREATE TABLE IF NOT EXISTS receipts (
    chat TEXT NOT NULL, wire_id TEXT NOT NULL, person TEXT NOT NULL, expected INTEGER NOT NULL DEFAULT 0,
    delivered_at INTEGER NOT NULL DEFAULT 0, read_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (chat, wire_id, person)
);
CREATE INDEX IF NOT EXISTS receipts_by_person ON receipts (person);
CREATE TABLE IF NOT EXISTS drafts (chat TEXT PRIMARY KEY, text TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS stickers (
    sha BLOB PRIMARY KEY, direct_path TEXT NOT NULL DEFAULT '', media_key BLOB NOT NULL DEFAULT x'',
    enc_sha BLOB, length INTEGER NOT NULL DEFAULT 0, mime TEXT NOT NULL DEFAULT 'image/webp',
    width INTEGER NOT NULL DEFAULT 0, height INTEGER NOT NULL DEFAULT 0, favorite INTEGER NOT NULL DEFAULT 0,
    favorited_at INTEGER NOT NULL DEFAULT 0, used_at INTEGER NOT NULL DEFAULT 0, local_path TEXT
);
";

pub(super) const SEARCH_REMOVED: &str = "
CREATE TRIGGER IF NOT EXISTS search_removed AFTER DELETE ON messages BEGIN
    DELETE FROM message_search WHERE rowid = (old.ts << 30) | old.rowid;
    DELETE FROM search_queue WHERE message = old.rowid;
END;
";

pub(super) type Migration = fn(&Connection) -> rusqlite::Result<()>;

// Each entry runs once. Add new ones at the end and never change one that has been released.
pub(super) const MIGRATIONS: [Migration; 1] = [first_schema];

// Before migrations were numbered, user_version held a hash of the schema, which is far above this.
pub(super) const MOST_MIGRATIONS: i32 = 10_000;

pub(super) const UNNUMBERED_COLUMNS: [(&str, &str, &str); 21] = [
    ("chats", "archived", "INTEGER NOT NULL DEFAULT 0"),
    ("chats", "avatar", "TEXT"),
    ("chats", "avatar_checked", "INTEGER NOT NULL DEFAULT 0"),
    ("messages", "dl_path", "TEXT"),
    ("messages", "dl_key", "BLOB"),
    ("messages", "dl_sha", "BLOB"),
    ("messages", "dl_enc", "BLOB"),
    ("messages", "dl_len", "INTEGER"),
    ("messages", "dl_kind", "TEXT"),
    ("messages", "mime", "TEXT"),
    ("messages", "width", "INTEGER NOT NULL DEFAULT 0"),
    ("messages", "height", "INTEGER NOT NULL DEFAULT 0"),
    ("messages", "thumb", "BLOB"),
    ("messages", "local_path", "TEXT"),
    ("messages", "edited", "INTEGER NOT NULL DEFAULT 0"),
    ("messages", "revoked", "INTEGER NOT NULL DEFAULT 0"),
    ("messages", "expires", "INTEGER NOT NULL DEFAULT 0"),
    ("chats", "timer", "INTEGER NOT NULL DEFAULT 0"),
    ("messages", "mentions", "TEXT NOT NULL DEFAULT ''"),
    ("chats", "muted_until", "INTEGER NOT NULL DEFAULT 0"),
    ("chats", "emptied", "INTEGER NOT NULL DEFAULT 0"),
];

pub(super) fn first_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(SCHEMA)?;
    db.execute_batch(SEARCH_REMOVED)?;
    for (table, column, definition) in UNNUMBERED_COLUMNS {
        let present = db
            .prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")?
            .exists(params![table, column])?;
        if !present {
            db.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"), [])?;
        }
    }
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS messages_by_expiry ON messages (expires) WHERE expires > 0;
         INSERT OR IGNORE INTO search_queue (message) SELECT rowid FROM messages
         WHERE text <> '' AND (ts << 30) | rowid NOT IN (SELECT id FROM message_search_docsize);",
    )
}

pub(super) fn applied_migrations(db: &Connection) -> rusqlite::Result<i32> {
    let version: i32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    Ok(if version > MOST_MIGRATIONS { 0 } else { version })
}

pub(super) fn migrate(db: &Connection) -> rusqlite::Result<()> {
    for (number, migration) in (1..).zip(MIGRATIONS) {
        if applied_migrations(db)? >= number {
            continue;
        }
        let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
        migration(&tx)?;
        tx.pragma_update(None, "user_version", number)?;
        tx.commit()?;
    }
    Ok(())
}

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbol::db;
use kwebbol::model::{Delivery, Media, Message, Sender, VoiceNote, local_time};
use rusqlite::{Connection, params};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(0);

struct TemporaryDatabase {
    root: PathBuf,
    connection: Option<Connection>,
}

impl TemporaryDatabase {
    fn new() -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("kwebbol-db-{}-{sequence}", std::process::id()));
        let path = root.join("kwebbol/messages.db");
        let connection = db::open(&path).expect("temporary database opens");
        Self {
            root,
            connection: Some(connection),
        }
    }

    fn connection(&self) -> &Connection {
        self.connection.as_ref().expect("database is open")
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        drop(self.connection.take());
        std::fs::remove_dir_all(&self.root).expect("temporary database directory is removed");
    }
}

fn insert_message(db: &Connection, wire_id: &str, timestamp: i64, text: &str) {
    db.execute(
        "INSERT INTO messages (chat, wire_id, from_me, ts, text)
         VALUES ('chat@s.whatsapp.net', ?1, 0, ?2, ?3)",
        params![wire_id, timestamp, text],
    )
    .expect("message is stored");
}

#[test]
fn account_cleanup_removes_all_account_rows() {
    let database = TemporaryDatabase::new();
    let connection = database.connection();
    connection
        .execute(
            "INSERT INTO chats (jid, last_ts) VALUES ('chat@s.whatsapp.net', 1)",
            [],
        )
        .expect("chat is stored");
    insert_message(connection, "message", 1, "private");
    connection
        .execute(
            "INSERT INTO names (jid, name, rank) VALUES ('contact', 'Contact', 1)",
            [],
        )
        .expect("contact is stored");
    connection
        .execute("INSERT INTO aliases (lid, pn) VALUES ('lid', 'phone')", [])
        .expect("alias is stored");
    connection
        .execute(
            "INSERT INTO reactions (chat, target, sender, emoji) VALUES ('chat', 'message', 'sender', '👍')",
            [],
        )
        .expect("reaction is stored");
    connection
        .execute(
            "INSERT INTO polls (chat, wire_id, question, options, creator) VALUES ('chat', 'poll', 'Q?', 'A', 'creator')",
            [],
        )
        .expect("poll is stored");
    connection
        .execute(
            "INSERT INTO poll_votes (chat, poll_id, voter, hashes) VALUES ('chat', 'poll', 'voter', X'01')",
            [],
        )
        .expect("poll vote is stored");
    db::set_meta(connection, "me_jid", "me").expect("account metadata is stored");

    db::clear_account(connection).expect("account cleanup succeeds");

    for table in [
        "messages",
        "chats",
        "names",
        "aliases",
        "reactions",
        "polls",
        "poll_votes",
        "meta",
    ] {
        let count = connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("table count can be read");
        assert_eq!(count, 0, "{table} should be empty after logout");
    }
}

#[test]
fn search_covers_messages_older_than_the_initial_page() {
    let database = TemporaryDatabase::new();
    let connection = database.connection();
    connection
        .execute(
            "INSERT INTO chats (jid, last_ts) VALUES ('chat@s.whatsapp.net', 450)",
            [],
        )
        .expect("chat is stored");
    for timestamp in 1..=450 {
        let text = if timestamp == 1 {
            "Old Needle"
        } else {
            "message"
        };
        insert_message(connection, &format!("message-{timestamp}"), timestamp, text);
    }

    let latest = db::load_thread(connection, "chat@s.whatsapp.net", db::THREAD_LIMIT)
        .expect("recent messages load");
    let matches = db::search_messages(connection, "chat@s.whatsapp.net", "needle")
        .expect("full history search succeeds");

    assert!(
        !latest
            .iter()
            .any(|message| message.wire_id.as_deref() == Some("message-1"))
    );
    assert_eq!(matches, vec!["message-1"]);
    assert!(
        db::search_messages(connection, "chat@s.whatsapp.net", "%")
            .expect("literal wildcard search succeeds")
            .is_empty()
    );
}

#[test]
fn search_across_chats_returns_the_newest_matches_with_their_chat_and_sender() {
    let database = TemporaryDatabase::new();
    let connection = database.connection();
    connection
        .execute_batch(
            "INSERT INTO names (jid, name, rank) VALUES ('ann@s.whatsapp.net', 'Ann', 2);
             INSERT INTO messages (chat, wire_id, sender, from_me, ts, text)
             VALUES ('ann@s.whatsapp.net', 'a1', 'ann@s.whatsapp.net', 0, 10, 'Lunch at noon?'),
                    ('team@g.us', 'g1', '', 1, 20, 'No lunch today'),
                    ('team@g.us', 'g2', '', 1, 30, 'Something else');
             INSERT INTO messages (chat, wire_id, from_me, ts, text, revoked)
             VALUES ('team@g.us', 'g3', 1, 40, 'lunch', 1);",
        )
        .expect("messages are stored");

    let found = db::search_all_messages(connection, " LUNCH ", 10).expect("search succeeds");

    let ids: Vec<_> = found.iter().map(|found| (found.chat.as_str(), found.wire_id.as_str())).collect();
    assert_eq!(ids, vec![("team@g.us", "g1"), ("ann@s.whatsapp.net", "a1")]);
    assert_eq!(found[0].sender, Sender::Me);
    assert_eq!(found[1].sender, Sender::Contact("Ann".into()));
    assert_eq!(found[1].ts, 10);
    assert_eq!(found[1].text, "Lunch at noon?");
    assert_eq!(db::search_all_messages(connection, "lunch", 1).expect("search succeeds").len(), 1);
    assert!(db::search_all_messages(connection, "  ", 10).expect("search succeeds").is_empty());
}

#[test]
fn thread_pages_and_chat_previews_keep_chronological_order() {
    let database = TemporaryDatabase::new();
    let connection = database.connection();
    connection
        .execute(
            "INSERT INTO chats (jid, last_ts) VALUES ('chat@s.whatsapp.net', 5)",
            [],
        )
        .expect("chat is stored");
    for timestamp in 1..=5 {
        insert_message(
            connection,
            &format!("message-{timestamp}"),
            timestamp,
            "text",
        );
    }

    let latest = db::load_thread(connection, "chat@s.whatsapp.net", 2).expect("latest page loads");
    let older = db::load_thread_before(connection, "chat@s.whatsapp.net", "message-4", 2)
        .expect("older page loads");
    let newer = db::load_thread_after(connection, "chat@s.whatsapp.net", "message-3", 2)
        .expect("newer page loads");
    let around = db::load_thread_around(connection, "chat@s.whatsapp.net", "message-3", 1, 1)
        .expect("centered page loads");
    let chats = db::load_chats(connection).expect("chat list loads");

    assert_eq!(latest[0].wire_id.as_deref(), Some("message-4"));
    assert_eq!(latest[1].wire_id.as_deref(), Some("message-5"));
    assert_eq!(older[0].wire_id.as_deref(), Some("message-2"));
    assert_eq!(older[1].wire_id.as_deref(), Some("message-3"));
    assert_eq!(newer[0].wire_id.as_deref(), Some("message-4"));
    assert_eq!(newer[1].wire_id.as_deref(), Some("message-5"));
    assert_eq!(around[0].wire_id.as_deref(), Some("message-2"));
    assert_eq!(around[1].wire_id.as_deref(), Some("message-3"));
    assert_eq!(around[2].wire_id.as_deref(), Some("message-4"));
    assert_eq!(
        chats[0]
            .preview
            .as_ref()
            .and_then(|message| message.wire_id.as_deref()),
        Some("message-5")
    );
}

#[cfg(unix)]
#[test]
fn database_and_parent_directory_have_private_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    let mode = |path: &std::path::Path| {
        std::fs::metadata(path)
            .expect("path exists")
            .permissions()
            .mode()
            & 0o777
    };

    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().expect("database has a parent")), 0o700);
}

#[test]
fn voice_notes_keep_their_waveform() {
    let mut database = TemporaryDatabase::new();
    let notes = [
        VoiceNote {
            seconds: 12,
            waveform: [0, 7, 64, 100].into(),
        },
        VoiceNote {
            seconds: 3,
            waveform: [].into(),
        },
    ];
    let messages: Vec<_> = notes
        .iter()
        .enumerate()
        .map(|(ix, note)| db::StoredMessage {
            chat: "chat@s.whatsapp.net".to_string(),
            sender_name: String::new(),
            message: Message {
                id: 0,
                wire_id: Some(format!("voice-{ix}").into()),
                sender: Sender::Me,
                sender_jid: None,
                sent_at: local_time(100 + ix as i64),
                text: String::new().into(),
                media: Media::Voice(note.clone()),
                link: None,
                quote: None,
                delivery: Delivery::Sent,
                attachment: None,
                edited: false,
                revoked: false,
                reactions: Vec::new(),
                mentions: Vec::new(),
            },
            keys: None,
            thumb: None,
            expires: 0,
        })
        .collect();
    let connection = database.connection.as_mut().expect("database is open");
    db::save_messages(connection, &messages).expect("voice notes are stored");
    let loaded = db::load_thread(connection, "chat@s.whatsapp.net", db::THREAD_LIMIT).expect("thread loads");
    let loaded: Vec<_> = loaded
        .into_iter()
        .filter_map(|message| match message.media {
            Media::Voice(note) => Some(note),
            _ => None,
        })
        .collect();
    assert_eq!(loaded, notes);
}

#[test]
fn view_once_messages_are_stored_without_keys_or_a_thumbnail() {
    let mut database = TemporaryDatabase::new();
    let message = db::StoredMessage {
        chat: "chat@s.whatsapp.net".to_string(),
        sender_name: String::new(),
        message: Message {
            id: 0,
            wire_id: Some("view-once".into()),
            sender: Sender::Me,
            sender_jid: None,
            sent_at: local_time(100),
            text: String::new().into(),
            media: Media::ViewOnce("View once photo".into()),
            link: None,
            quote: None,
            delivery: Delivery::Sent,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
        },
        keys: None,
        thumb: None,
        expires: 0,
    };
    let connection = database.connection.as_mut().expect("database is open");
    db::save_messages(connection, &[message]).expect("view once message is stored");
    let loaded = db::load_thread(connection, "chat@s.whatsapp.net", db::THREAD_LIMIT).expect("thread loads");
    let [loaded] = loaded.as_slice() else {
        panic!("one message is loaded");
    };
    assert!(matches!(&loaded.media, Media::ViewOnce(label) if label.as_ref() == "View once photo"));
    assert!(loaded.attachment.is_none());
}

#[test]
fn reopening_keeps_rows_and_adds_columns_that_an_older_version_lacks() {
    let mut database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    database
        .connection()
        .execute_batch(
            "INSERT INTO chats (jid, last_ts) VALUES ('chat@s.whatsapp.net', 1);
             ALTER TABLE chats DROP COLUMN archived;
             PRAGMA user_version = 0;",
        )
        .expect("database looks like an older version");
    drop(database.connection.take());

    for _ in 0..2 {
        let reopened = db::open(&path).expect("database reopens");
        let archived: bool = reopened
            .query_row("SELECT archived FROM chats", [], |row| row.get(0))
            .expect("column is back and the chat is kept");
        assert!(!archived);
    }
}

#[test]
fn a_batch_keeps_its_other_writes_when_one_row_fails() {
    let mut database = TemporaryDatabase::new();
    let connection = database.connection.as_mut().expect("database is open");
    let message = db::StoredMessage {
        chat: "chat@s.whatsapp.net".to_string(),
        sender_name: String::new(),
        message: Message {
            id: 0,
            wire_id: Some("in-batch".into()),
            sender: Sender::Me,
            sender_jid: None,
            sent_at: local_time(100),
            text: "kept".into(),
            media: Media::None,
            link: None,
            quote: None,
            delivery: Delivery::Sent,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
        },
        keys: None,
        thumb: None,
        expires: 0,
    };

    db::begin_batch(connection).expect("batch starts");
    db::save_name(connection, "ann@s.whatsapp.net", "Ann", db::NameRank::PushName).expect("name is stored");
    assert!(connection.execute("INSERT INTO meta (key, value) VALUES ('broken', NULL)", []).is_err());
    db::save_messages(connection, &[message]).expect("messages are stored inside the batch");
    db::end_batch(connection).expect("batch commits");

    let reader = Connection::open(database.root.join("kwebbol/messages.db")).expect("second connection opens");
    let names: i64 = reader
        .query_row("SELECT count(*) FROM names", [], |row| row.get(0))
        .expect("names are counted");
    let texts: Vec<String> = reader
        .query_row("SELECT group_concat(text) FROM messages", [], |row| row.get(0))
        .map(|text: String| vec![text])
        .expect("messages are read");
    assert_eq!(names, 1);
    assert_eq!(texts, vec!["kept".to_string()]);
    assert!(connection.is_autocommit());
    db::end_batch(connection).expect("ending twice does nothing");
}

#[test]
fn expired_messages_are_removed_with_their_reactions_and_timers_survive_an_upgrade() {
    let mut database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    database
        .connection()
        .execute_batch(
            "DROP INDEX messages_by_expiry;
             ALTER TABLE messages DROP COLUMN expires;
             ALTER TABLE chats DROP COLUMN timer;
             INSERT INTO chats (jid, last_ts) VALUES ('chat@s.whatsapp.net', 300);
             PRAGMA user_version = 0;",
        )
        .expect("database looks like an older version");
    drop(database.connection.take());
    database.connection = Some(db::open(&path).expect("database reopens"));
    let connection = database.connection();

    db::set_chat_timer(connection, "chat@s.whatsapp.net", 86_400).expect("timer is stored");
    assert_eq!(db::chat_timer(connection, "chat@s.whatsapp.net"), 86_400);
    assert_eq!(db::chat_timer(connection, "other@s.whatsapp.net"), 0);
    assert_eq!(db::expires_at(100, 0), 0);
    assert_eq!(db::expires_at(100, 60), 160);
    connection
        .execute_batch(
            "INSERT INTO messages (chat, wire_id, from_me, ts, text, expires, local_path)
             VALUES ('chat@s.whatsapp.net', 'gone', 0, 100, 'old', 200, '/cache/gone.jpg'),
                    ('chat@s.whatsapp.net', 'later', 0, 150, 'new', 400, NULL),
                    ('chat@s.whatsapp.net', 'kept', 0, 300, 'stays', 0, NULL);
             INSERT INTO reactions VALUES ('chat@s.whatsapp.net', 'gone', 'ann@s.whatsapp.net', 'x');",
        )
        .expect("messages are stored");

    let gone = db::remove_expired(connection, 300).expect("expired messages are removed");

    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].wire_id, "gone");
    assert_eq!(gone[0].file.as_deref(), Some("/cache/gone.jpg"));
    let left: String = connection
        .query_row("SELECT group_concat(wire_id, ',') FROM (SELECT wire_id FROM messages ORDER BY ts)", [], |row| row.get(0))
        .expect("messages are read");
    assert_eq!(left, "later,kept");
    let reactions: i64 = connection
        .query_row("SELECT count(*) FROM reactions", [], |row| row.get(0))
        .expect("reactions are counted");
    assert_eq!(reactions, 0);
}

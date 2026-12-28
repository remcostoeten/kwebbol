use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::NaiveDate;
use kwebbol::db;
use kwebbol::model::{Delivery, LiveLocation, Media, Message, Sender, SharedContact, VoiceNote, local_time, unix_seconds};
use kwebbol::search;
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
    connection
        .execute("INSERT INTO searches (text, used) VALUES ('private', 1)", [])
        .expect("search is stored");
    insert_message(connection, "waiting", 2, "not indexed yet");
    db::set_meta(connection, "me_jid", "me").expect("account metadata is stored");
    db::keep_unsent_mark(connection, "chat@s.whatsapp.net", true).expect("mark is kept");
    db::keep_unsent_receipts(connection, "chat@s.whatsapp.net", None, &["message".to_string()])
        .expect("receipt is kept");
    kwebbol::receipts::save_receipt(connection, "chat@s.whatsapp.net", "message", "contact", 1, 0)
        .expect("receipt is stored");
    db::save_draft(connection, "chat@s.whatsapp.net", "half a sentence").expect("draft is kept");
    kwebbol::stickers::save_sticker(connection, &Default::default(), None).expect("sticker is stored");

    db::clear_account(connection).expect("account cleanup succeeds");

    for table in [
        "messages",
        "chats",
        "names",
        "aliases",
        "reactions",
        "polls",
        "poll_votes",
        "searches",
        "search_queue",
        "message_search_docsize",
        "meta",
        "unsent_marks",
        "unsent_receipts",
        "receipts",
        "drafts",
        "stickers",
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
             INSERT INTO chats (jid, last_ts) VALUES ('ann@s.whatsapp.net', 10), ('team@g.us', 40);
             INSERT INTO messages (chat, wire_id, sender, from_me, ts, text)
             VALUES ('ann@s.whatsapp.net', 'a1', 'ann@s.whatsapp.net', 0, 10, 'Lunch at noon?'),
                    ('team@g.us', 'g1', '', 1, 20, 'No lunch today'),
                    ('team@g.us', 'g2', '', 1, 30, 'Something else');
             INSERT INTO messages (chat, wire_id, from_me, ts, text, revoked)
             VALUES ('team@g.us', 'g3', 1, 40, 'lunch', 1);",
        )
        .expect("messages are stored");

    let today = NaiveDate::from_ymd_opt(2026, 3, 18).expect("valid date");
    let lunch = search::parse(" LUNCH ").expect("search parses");
    let found = db::search_all_messages(connection, &lunch, today, None, 10).expect("search succeeds");

    let ids: Vec<_> = found.iter().map(|found| (found.chat.as_str(), found.wire_id.as_str())).collect();
    assert_eq!(ids, vec![("team@g.us", "g1"), ("ann@s.whatsapp.net", "a1")]);
    assert_eq!(found[0].sender, Sender::Me);
    assert_eq!(found[1].sender, Sender::Contact("Ann".into()));
    assert_eq!(found[1].ts, 10);
    assert_eq!(found[1].text, "Lunch at noon?");
    assert_eq!(db::search_all_messages(connection, &lunch, today, None, 1).expect("search succeeds").len(), 1);
    let blank = search::parse("  ").expect("search parses");
    assert!(db::search_all_messages(connection, &blank, today, None, 10).expect("search succeeds").is_empty());
}

fn local(year: i32, month: u32, day: u32, hour: u32) -> i64 {
    let at = NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|date| date.and_hms_opt(hour, 0, 0))
        .expect("valid time");
    unix_seconds(at)
}

fn put(db: &Connection, chat: &str, wire_id: &str, sender: &str, ts: i64, text: &str) {
    db.execute(
        "INSERT INTO messages (chat, wire_id, sender, from_me, ts, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![chat, wire_id, sender, sender.is_empty(), ts, text],
    )
    .expect("message is stored");
}

fn set(db: &Connection, wire_id: &str, column: &str, value: &dyn rusqlite::ToSql) {
    db.execute(&format!("UPDATE messages SET {column} = ?2 WHERE wire_id = ?1"), params![wire_id, value])
        .expect("message is changed");
}

fn find(db: &Connection, text: &str) -> Vec<String> {
    let today = NaiveDate::from_ymd_opt(2026, 3, 18).expect("valid date");
    let query = search::parse(text).expect("search parses");
    db::search_all_messages(db, &query, today, None, 50)
        .expect("search succeeds")
        .into_iter()
        .map(|found| found.wire_id)
        .collect()
}

#[test]
fn searches_with_filters_find_the_right_messages() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    db.execute_batch(
        "INSERT INTO chats (jid, name, is_group, last_ts) VALUES ('family@g.us', 'Family', 1, 1);
         INSERT INTO chats (jid, name, is_group, archived, last_ts) VALUES ('work@g.us', 'Work', 1, 1, 1);
         INSERT INTO chats (jid, name, pinned, unread, last_ts) VALUES ('31612345678@s.whatsapp.net', '', 1, 2, 1);
         INSERT INTO names (jid, name, rank) VALUES ('31612345678@s.whatsapp.net', 'Lotte', 2);
         INSERT INTO names (jid, name, rank) VALUES ('piet@s.whatsapp.net', 'Piet', 2);
         INSERT INTO reactions (chat, target, sender, emoji) VALUES ('family@g.us', 'f2', 'x', '👍');",
    )
    .expect("chats are stored");
    let lotte = "31612345678@s.whatsapp.net";
    let piet = "piet@s.whatsapp.net";
    put(db, "family@g.us", "f1", lotte, local(2026, 3, 10, 12), "Look at this");
    put(db, "family@g.us", "f2", piet, local(2026, 3, 11, 12), "Dinner on friday at the Café");
    put(db, "family@g.us", "f3", "", local(2026, 3, 12, 23), "dinner saturday?");
    put(db, "family@g.us", "f4", "", local(2026, 3, 1, 12), "counted 1000 coins");
    put(db, "work@g.us", "w1", piet, local(2025, 12, 20, 9), "Invoice for December");
    put(db, "work@g.us", "w2", piet, local(2026, 2, 2, 9), "Invoice for January");
    put(db, lotte, "l1", lotte, local(2026, 1, 15, 10), "invoice paid, 100% sure");
    put(db, lotte, "l2", "", local(2026, 3, 10, 8), "see https://example.com");
    put(db, lotte, "l3", "", local(2026, 3, 11, 9), "See you tomorrow");
    put(db, lotte, "l4", lotte, local(2026, 3, 17, 7), "");
    put(db, lotte, "l5", lotte, local(2026, 3, 16, 7), "");
    set(db, "f1", "media", &"photo");
    set(db, "f3", "quote_id", &"f2");
    set(db, "w2", "media", &"file");
    set(db, "w2", "media_meta", &"invoice-january.pdf\u{1f}PDF, 1 MB");
    set(db, "l2", "delivery", &4);
    set(db, "l3", "edited", &1);
    set(db, "l4", "media", &"voice");
    set(db, "l4", "media_meta", &"150\u{1f}0a0b");
    set(db, "l5", "revoked", &1);

    check_filters(db);
    index(&database, 3);
    check_filters(db);
    index(&database, 100);
    assert_eq!(waiting(db), 0);
    check_filters(db);
}

fn check_filters(db: &Connection) {
    assert_eq!(find(db, "dinner"), ["f3", "f2"]);
    assert_eq!(find(db, "CAFE"), ["f2"]);
    assert_eq!(find(db, "\"see you tomorrow\""), ["l3"]);
    assert_eq!(find(db, "dinner -friday"), ["f3"]);
    assert_eq!(find(db, "dinner (friday OR saturday)"), ["f3", "f2"]);
    assert_eq!(find(db, "in:family from:lotte has:photo"), ["f1"]);
    assert_eq!(find(db, "invoice -in:work after:2026-01-01"), ["l1"]);
    assert_eq!(find(db, "from:me has:link during:last-week"), ["l2"]);
    assert_eq!(find(db, "in:family in:work"), ["f3", "f2", "f1", "f4", "w2", "w1"]);
    assert_eq!(find(db, "-in:family -in:work"), ["l4", "l3", "l2", "l1"]);
    assert_eq!(find(db, "in:lotte"), ["l4", "l3", "l2", "l1"]);
    assert_eq!(find(db, "in:612345"), ["l4", "l3", "l2", "l1"]);
    assert!(find(db, "in:\"Team 6\"").is_empty());
    assert_eq!(find(db, "in:groups -in:archived"), ["f3", "f2", "f1", "f4"]);
    assert_eq!(find(db, "in:private"), ["l4", "l3", "l2", "l1"]);
    assert_eq!(find(db, "in:pinned in:unread"), ["l4", "l3", "l2", "l1"]);
    assert_eq!(find(db, "from:lotte"), ["l4", "f1", "l1"]);
    assert_eq!(find(db, "to:lotte"), ["l3", "l2"]);
    assert_eq!(find(db, "has:quote"), ["f3"]);
    assert_eq!(find(db, "has:reaction"), ["f2"]);
    assert_eq!(find(db, "file:PDF"), ["w2"]);
    assert_eq!(find(db, "has:voice longer:2m"), ["l4"]);
    assert!(find(db, "longer:3m").is_empty());
    assert_eq!(find(db, "is:edited"), ["l3"]);
    assert_eq!(find(db, "is:failed"), ["l2"]);
    assert_eq!(find(db, "is:deleted"), ["l5"]);
    assert_eq!(find(db, "is:unanswered"), ["l4", "w2", "w1"]);
    assert_eq!(find(db, "at:22:00-06:00"), ["f3"]);
    assert_eq!(find(db, "at:9"), ["l3", "w2", "w1"]);
    assert_eq!(find(db, "on:2026-03-11"), ["f2", "l3"]);
    assert_eq!(find(db, "before:2026-01-01"), ["w1"]);
    assert_eq!(find(db, "dinner sort:oldest"), ["f2", "f3"]);
    assert_eq!(find(db, "100%"), ["l1"]);
    assert_eq!(find(db, "\"it's\" OR \"50%\""), Vec::<String>::new());
}

fn index(database: &TemporaryDatabase, count: usize) -> usize {
    let path = database.root.join("kwebbol/messages.db");
    let mut connection = db::open(&path).expect("database opens");
    db::index_messages(&mut connection, count).expect("messages are indexed")
}

fn waiting(db: &Connection) -> i64 {
    db.query_row("SELECT COUNT(*) FROM search_queue", [], |row| row.get(0))
        .expect("queue can be read")
}

fn add_chat(db: &Connection) {
    db.execute("INSERT INTO chats (jid, name, last_ts) VALUES ('chat@s.whatsapp.net', 'Chat', 1)", [])
        .expect("chat is stored");
}

#[test]
fn the_index_follows_new_edited_deleted_and_expired_messages() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_chat(db);
    for (ix, text) in ["first dinner", "second dinner", "third dinner", "fourth dinner"].iter().enumerate() {
        insert_message(db, &format!("m{ix}"), 100 + ix as i64, text);
    }
    assert_eq!(index(&database, 2), 2);
    assert_eq!(waiting(db), 2);
    assert_eq!(find(db, "dinner"), ["m3", "m2", "m1", "m0"]);
    assert_eq!(index(&database, 10), 2);
    assert_eq!(find(db, "dinner"), ["m3", "m2", "m1", "m0"]);

    db::apply_edit(db, "chat@s.whatsapp.net", "m3", "lunch instead").expect("message is edited");
    db::apply_revoke(db, "chat@s.whatsapp.net", "m2", false).expect("message is deleted");
    set(db, "m1", "expires", &500);
    assert_eq!(db::remove_expired(db, 600).expect("expired messages go").len(), 1);
    for _ in 0..2 {
        assert_eq!(find(db, "dinner"), ["m0"]);
        assert_eq!(find(db, "lunch"), ["m3"]);
        index(&database, 10);
    }
    let indexed: i64 = db
        .query_row("SELECT COUNT(*) FROM message_search_docsize", [], |row| row.get(0))
        .expect("index can be read");
    assert_eq!(indexed, 2);
}

#[test]
fn short_words_accents_and_quotes_match_in_the_index() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_chat(db);
    insert_message(db, "a", 1, "Ga je mee naar Café \"Zó\"?");
    insert_message(db, "b", 2, "Straße 5");
    index(&database, 10);
    assert_eq!(find(db, "je"), ["a"]);
    assert_eq!(find(db, "5"), ["b"]);
    assert_eq!(find(db, "cafe"), ["a"]);
    assert_eq!(find(db, "STRASSE"), ["b"]);
    assert_eq!(find(db, "mee -je"), Vec::<String>::new());
    assert_eq!(find(db, "cafe OR 5"), ["b", "a"]);
    assert_eq!(find(db, "fé"), ["a"]);
}

#[test]
fn a_database_from_the_previous_version_is_indexed() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_chat(db);
    db.execute_batch(
        "DROP TRIGGER search_added; DROP TRIGGER search_changed; DROP TRIGGER search_removed;
         DROP TABLE message_search; DROP TABLE search_queue; DROP TABLE searches;
         DROP INDEX messages_by_date; PRAGMA user_version = 1;",
    )
    .expect("the database looks like an older one");
    insert_message(db, "old", 1, "an old message");
    assert_eq!(index(&database, 10), 1);
    assert_eq!(find(db, "old"), ["old"]);
    db.pragma_update(None, "user_version", 2).expect("version is changed");
    assert_eq!(index(&database, 10), 0);
    assert!(db::load_searches(db).expect("searches load").is_empty());
}

#[test]
fn results_come_in_pages_and_are_counted() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_chat(db);
    for ix in 0..25 {
        insert_message(db, &format!("m{ix:02}"), 1000 + ix / 3, "the same words");
        if ix == 12 {
            index(&database, 100);
        }
    }
    let today = NaiveDate::from_ymd_opt(2026, 3, 18).expect("valid date");
    for text in ["same", "in:chat", "same sort:oldest"] {
        let query = search::parse(text).expect("search parses");
        let all = db::search_all_messages(db, &query, today, None, 100).expect("search succeeds");
        assert_eq!(all.len(), 25);
        assert_eq!(db::count_messages(db, &query, today).expect("count succeeds"), 25);
        let mut paged = Vec::new();
        loop {
            let page = db::search_all_messages(db, &query, today, paged.last(), 7).expect("page loads");
            if page.is_empty() {
                break;
            }
            paged.extend(page);
        }
        let ids = |found: &[db::FoundMessage]| found.iter().map(|found| found.wire_id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&paged), ids(&all));
    }
}

#[test]
fn searches_are_stored() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    let search = |text: &str, name: &str, used| db::StoredSearch {
        text: text.into(),
        name: name.into(),
        used,
    };
    let searches = vec![search("from:lotte", "", 9), search("has:photo", "Photos", 3)];
    db::store_searches(db, &searches).expect("searches are stored");
    assert_eq!(db::load_searches(db).expect("searches load"), searches);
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
                starred: false,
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
            starred: false,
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
            starred: false,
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

#[test]
fn kept_deletions_keep_the_text_of_others_only() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_chat(db);
    insert_message(db, "theirs", 100, "see you at eight");
    insert_message(db, "mine", 101, "on my way");
    set(db, "mine", "from_me", &1);
    for wire_id in ["theirs", "mine"] {
        db::apply_revoke(db, "chat@s.whatsapp.net", wire_id, true).expect("message is deleted");
    }
    let rows: Vec<(String, String, bool)> = db
        .prepare("SELECT wire_id, text, revoked FROM messages ORDER BY ts")
        .and_then(|mut query| query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect())
        .expect("messages can be read");
    assert_eq!(
        rows,
        [("theirs".to_string(), "see you at eight".to_string(), true), ("mine".to_string(), String::new(), true)]
    );
}

#[test]
fn kept_messages_outlive_their_timer() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_chat(db);
    for (ix, expires) in [500_i64, 900, 0, 500].iter().enumerate() {
        insert_message(db, &format!("m{ix}"), 100 + ix as i64, "dinner");
        set(db, &format!("m{ix}"), "expires", expires);
    }
    set(db, "m3", "media", &"view_once");
    assert_eq!(db::keep_expired(db, 600).expect("ended timers are kept"), 1);
    assert_eq!(db::remove_expired(db, 1_000).expect("expired messages go").len(), 2);
    let left: Vec<String> = db
        .prepare("SELECT wire_id FROM messages ORDER BY wire_id")
        .and_then(|mut query| query.query_map([], |row| row.get(0))?.collect())
        .expect("messages can be read");
    assert_eq!(left, ["m0", "m2"]);
}

#[test]
fn a_kept_message_that_arrives_again_stays_kept() {
    let mut database = TemporaryDatabase::new();
    let delivery = || db::StoredMessage {
        chat: "chat@s.whatsapp.net".to_string(),
        sender_name: String::new(),
        message: Message {
            id: 0,
            wire_id: Some("again".into()),
            sender: Sender::Me,
            sender_jid: None,
            sent_at: local_time(100),
            text: "dinner".into(),
            media: Media::None,
            link: None,
            quote: None,
            delivery: Delivery::Sent,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        },
        keys: None,
        thumb: None,
        expires: 500,
    };
    let connection = database.connection.as_mut().expect("database is open");
    db::save_messages(connection, &[delivery()]).expect("message is stored");
    assert_eq!(db::keep_expired(connection, 600).expect("ended timers are kept"), 1);
    db::save_messages(connection, &[delivery()]).expect("message is stored again");
    assert!(db::remove_expired(connection, 1_000).expect("nothing expires").is_empty());
}

#[test]
fn a_message_that_cannot_be_shown_is_stored_and_found_like_any_other() {
    let mut database = TemporaryDatabase::new();
    let message = db::StoredMessage {
        chat: "chat@s.whatsapp.net".to_string(),
        sender_name: "Lotte".to_string(),
        message: Message {
            id: 0,
            wire_id: Some("unsupported".into()),
            sender: Sender::Contact("Lotte".into()),
            sender_jid: Some("chat@s.whatsapp.net".into()),
            sent_at: local_time(100),
            text: String::new().into(),
            media: Media::Unsupported,
            link: None,
            quote: None,
            delivery: Delivery::Read,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        },
        keys: None,
        thumb: None,
        expires: 0,
    };
    let connection = database.connection.as_mut().expect("database is open");
    add_chat(connection);
    db::save_messages(connection, &[message]).expect("the message is stored");
    let loaded = db::load_thread(connection, "chat@s.whatsapp.net", db::THREAD_LIMIT).expect("thread loads");
    let [loaded] = loaded.as_slice() else {
        panic!("one message is loaded");
    };
    assert!(matches!(loaded.media, Media::Unsupported));
    assert_eq!(loaded.sent_at, local_time(100));
    assert!(!loaded.can_forward());
    let query = search::parse("from:lotte").expect("search parses");
    let today = NaiveDate::from_ymd_opt(2026, 3, 18).expect("valid date");
    assert_eq!(db::count_messages(connection, &query, today).expect("count succeeds"), 1);
}

#[test]
fn a_shared_contact_list_keeps_every_contact_in_order() {
    let mut database = TemporaryDatabase::new();
    let people = [("Lotte", "+31612345678"), ("Sam", ""), ("Noor", "+31687654321")].map(|(name, number)| SharedContact {
        name: name.into(),
        number: number.into(),
    });
    let message = db::StoredMessage {
        chat: "chat@s.whatsapp.net".to_string(),
        sender_name: String::new(),
        message: Message {
            id: 0,
            wire_id: Some("contacts".into()),
            sender: Sender::Me,
            sender_jid: None,
            sent_at: local_time(100),
            text: String::new().into(),
            media: Media::contacts(people.to_vec()),
            link: None,
            quote: None,
            delivery: Delivery::Sent,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        },
        keys: None,
        thumb: None,
        expires: 0,
    };
    let connection = database.connection.as_mut().expect("database is open");
    db::save_messages(connection, &[message]).expect("the message is stored");
    let loaded = db::load_thread(connection, "chat@s.whatsapp.net", db::THREAD_LIMIT).expect("thread loads");
    let [loaded] = loaded.as_slice() else {
        panic!("one message is loaded");
    };
    assert!(matches!(&loaded.media, Media::Contacts(list) if list[..] == people));
}

#[test]
fn a_live_location_keeps_where_and_when_sharing_ended() {
    let mut database = TemporaryDatabase::new();
    let shared = |lat: f64, stopped: bool| db::StoredMessage {
        chat: "chat@s.whatsapp.net".to_string(),
        sender_name: String::new(),
        message: Message {
            id: 0,
            wire_id: Some("live".into()),
            sender: Sender::Me,
            sender_jid: None,
            sent_at: local_time(100),
            text: String::new().into(),
            media: Media::LiveLocation(LiveLocation {
                lat,
                lng: 4.89,
                until: stopped.then(|| local_time(1_000)),
                stopped,
            }),
            link: None,
            quote: None,
            delivery: Delivery::Sent,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        },
        keys: None,
        thumb: None,
        expires: 0,
    };
    let connection = database.connection.as_mut().expect("database is open");
    for message in [shared(52.37, false), shared(52.40, true), shared(52.37, false)] {
        db::save_messages(connection, &[message]).expect("the message is stored");
    }
    let loaded = db::load_thread(connection, "chat@s.whatsapp.net", db::THREAD_LIMIT).expect("thread loads");
    let [loaded] = loaded.as_slice() else {
        panic!("one message is loaded");
    };
    let expected = LiveLocation {
        lat: 52.40,
        lng: 4.89,
        until: Some(local_time(1_000)),
        stopped: true,
    };
    assert!(matches!(loaded.media, Media::LiveLocation(live) if live == expected));
}

#[test]
fn an_unsent_read_change_waits_as_long_as_it_fits_the_chat() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_chat(db);
    let chat = "chat@s.whatsapp.net";
    db::keep_unsent_mark(db, chat, false).expect("unread is kept");
    db::keep_unsent_mark(db, chat, true).expect("read replaces it");
    assert_eq!(db::unsent_marks(db).expect("marks load"), [(chat.to_string(), true)]);
    db::drop_unsent_mark(db, chat).expect("mark is dropped");
    assert!(db::unsent_marks(db).expect("marks load").is_empty());
    db::keep_unsent_mark(db, chat, true).expect("read is kept");
    db::add_unread(db, chat, 1).expect("a newer message arrives");
    assert!(db::unsent_marks(db).expect("marks load").is_empty());
}

#[test]
fn unsent_receipts_survive_an_upgrade_and_are_grouped_by_sender() {
    let mut database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    database
        .connection()
        .execute_batch("DROP TABLE unsent_marks; DROP TABLE unsent_receipts; PRAGMA user_version = 0;")
        .expect("database looks like an older version");
    drop(database.connection.take());
    let db = db::open(&path).expect("database reopens");
    let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    db::keep_unsent_receipts(&db, "group@g.us", Some("lotte"), &ids(&["a", "b"])).expect("receipts are kept");
    db::keep_unsent_receipts(&db, "group@g.us", Some("sam"), &ids(&["c"])).expect("receipts are kept");
    db::keep_unsent_receipts(&db, "group@g.us", Some("lotte"), &ids(&["a"])).expect("a receipt is kept once");
    let unsent = db::unsent_receipts(&db).expect("receipts load");
    assert_eq!(unsent.len(), 2);
    assert_eq!(unsent[0].sender.as_deref(), Some("lotte"));
    assert_eq!(unsent[0].ids, ids(&["a", "b"]));
    db::drop_unsent_receipts(&db, "group@g.us", &unsent[0].ids).expect("sent receipts are dropped");
    assert_eq!(db::unsent_receipts(&db).expect("receipts load").len(), 1);
}

fn add_messages_to_remove(db: &Connection) {
    db.execute_batch(
        "INSERT INTO chats (jid, last_ts, unread, pinned) VALUES ('chat@s.whatsapp.net', 300, 1, 1);
         INSERT INTO messages (chat, wire_id, from_me, ts, text, local_path)
         VALUES ('chat@s.whatsapp.net', 'old', 0, 100, 'old', '/cache/old.jpg'),
                ('chat@s.whatsapp.net', 'starred', 0, 200, 'keep me', NULL),
                ('chat@s.whatsapp.net', 'new', 0, 300, 'new', NULL);
         INSERT INTO stars VALUES ('chat@s.whatsapp.net', 'starred', 1);
         INSERT INTO reactions VALUES ('chat@s.whatsapp.net', 'old', 'ann@s.whatsapp.net', 'x');",
    )
    .expect("chat is stored");
}

fn wire_ids(db: &Connection) -> Vec<String> {
    let mut query = db
        .prepare("SELECT wire_id FROM messages ORDER BY ts")
        .expect("query is valid");
    let ids = query
        .query_map([], |row| row.get(0))
        .expect("messages are read")
        .collect::<rusqlite::Result<Vec<String>>>()
        .expect("ids are read");
    ids
}

#[test]
fn a_deleted_chat_leaves_the_list_unless_a_newer_message_is_left() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    let chat = "chat@s.whatsapp.net";

    let mut removed = db::delete_chat(db, chat, 200, 0).expect("older messages are deleted");
    removed.wire_ids.sort();
    assert_eq!(removed.wire_ids, ["old", "starred"]);
    assert_eq!(removed.files, ["/cache/old.jpg"]);
    assert!(!removed.gone);
    assert_eq!(db::load_chats(db).expect("chats are read").len(), 1);

    assert!(
        db::delete_chat(db, chat, 300, 0)
            .expect("chat is deleted")
            .gone
    );
    assert!(db::load_chats(db).expect("chats are read").is_empty());
    assert!(wire_ids(db).is_empty());
    let reactions: i64 = db
        .query_row("SELECT count(*) FROM reactions", [], |row| row.get(0))
        .expect("reactions are counted");
    assert_eq!(reactions, 0);
}

#[test]
fn a_removal_asked_for_here_keeps_what_arrives_afterwards() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    let chat = "chat@s.whatsapp.net";
    let seen = db::newest_row(db).expect("row is read");
    db.execute(
        "INSERT INTO messages (chat, wire_id, from_me, ts) VALUES (?1, 'late', 0, 9000)",
        [chat],
    )
    .expect("message arrives");

    assert!(
        !db::delete_chat(db, chat, 300, seen)
            .expect("chat is deleted")
            .gone
    );
    assert_eq!(wire_ids(db), ["late"]);
}

#[test]
fn a_cleared_chat_stays_in_the_list_and_keeps_its_stars_when_asked() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    let chat = "chat@s.whatsapp.net";

    db::clear_chat(db, chat, 300, 0, false).expect("chat is cleared");
    assert_eq!(wire_ids(db), ["starred"]);
    db::clear_chat(db, chat, 300, 0, true).expect("chat is cleared");
    assert!(wire_ids(db).is_empty());

    let chats = db::load_chats(db).expect("chats are read");
    assert_eq!(chats.len(), 1);
    assert!(chats[0].preview.is_none());
    assert_eq!(chats[0].unread, 0);
}

#[test]
fn a_message_deleted_for_you_leaves_a_file_that_another_message_shows() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    db.execute(
        "INSERT INTO messages (chat, wire_id, from_me, ts, local_path)
         VALUES ('other@s.whatsapp.net', 'copy', 1, 400, '/cache/old.jpg')",
        [],
    )
    .expect("forwarded message is stored");

    let removed = db::delete_message(db, "chat@s.whatsapp.net", "old").expect("message is deleted");
    assert_eq!(removed.wire_ids, ["old"]);
    assert!(removed.files.is_empty());
    let removed = db::delete_message(db, "other@s.whatsapp.net", "copy").expect("copy is deleted");
    assert_eq!(removed.files, ["/cache/old.jpg"]);
    let missing =
        db::delete_message(db, "chat@s.whatsapp.net", "missing").expect("nothing is deleted");
    assert!(missing.wire_ids.is_empty());
}

#[test]
fn the_phone_removes_up_to_the_newest_message_it_names() {
    assert_eq!(db::removal_cutoff(Some(100), Some(150), Some(900)), 150);
    assert_eq!(db::removal_cutoff(Some(100), None, Some(900)), 100);
    assert_eq!(db::removal_cutoff(None, None, Some(900)), 900);
    assert_eq!(db::removal_cutoff(None, None, None), i64::MAX);
}

#[test]
fn a_chat_can_be_emptied_after_an_upgrade() {
    let mut database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    database
        .connection()
        .execute_batch("ALTER TABLE chats DROP COLUMN emptied; PRAGMA user_version = 0;")
        .expect("database looks like an older version");
    drop(database.connection.take());
    database.connection = Some(db::open(&path).expect("database reopens"));
    let db = database.connection();
    add_messages_to_remove(db);

    db::clear_chat(db, "chat@s.whatsapp.net", 300, 0, true).expect("chat is cleared");

    assert_eq!(db::load_chats(db).expect("chats are read").len(), 1);
}

#[test]
fn the_phone_is_told_about_the_newest_message_or_the_named_one() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    let chat = "chat@s.whatsapp.net";

    let newest = db::message_key(db, chat, None).expect("chat has messages");
    assert_eq!((newest.wire_id.as_str(), newest.ts), ("new", 300));
    let named = db::message_key(db, chat, Some("old")).expect("message is stored");
    assert_eq!(
        (named.wire_id.as_str(), named.ts, named.from_me),
        ("old", 100, false)
    );
    assert!(db::message_key(db, "other@s.whatsapp.net", None).is_none());
}

#[test]
fn a_group_line_is_shown_but_not_searched_or_sent_to_the_phone() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    let chat = "chat@s.whatsapp.net";
    db.execute(
        "INSERT INTO messages (chat, wire_id, from_me, ts, media, media_meta)
         VALUES ('chat@s.whatsapp.net', 'line', 0, 400, 'notice', 'Anna added Bob')",
        [],
    )
    .expect("line is stored");

    let chats = db::load_chats(db).expect("chats are read");
    let preview = chats[0].preview.as_ref().expect("chat has a preview");
    assert!(matches!(&preview.media, Media::Notice(line) if line.as_ref() == "Anna added Bob"));
    let newest = db::message_key(db, chat, None).expect("chat has messages");
    assert_eq!(newest.wire_id, "new");
    let today = NaiveDate::from_ymd_opt(2026, 3, 18).expect("date exists");
    let unanswered = search::parse("is:unanswered").expect("search parses");
    let found = db::search_all_messages(db, &unanswered, today, None, 10).expect("search runs");
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|message| message.wire_id != "line"));
}

#[test]
fn what_was_shared_in_a_chat_is_listed_newest_first_without_deleted_messages() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    db.execute_batch(
        "INSERT INTO messages (chat, wire_id, from_me, ts, text, media, revoked) VALUES
            ('chat@s.whatsapp.net', 'photo', 0, 100, '', 'photo', 0),
            ('chat@s.whatsapp.net', 'gif', 1, 200, '', 'gif', 0),
            ('chat@s.whatsapp.net', 'file', 0, 300, '', 'file', 0),
            ('chat@s.whatsapp.net', 'link', 0, 400, 'See HTTPS://example.com', '', 0),
            ('chat@s.whatsapp.net', 'gone', 0, 500, 'https://example.com', 'photo', 1),
            ('chat@s.whatsapp.net', 'voice', 0, 600, 'no address', 'voice', 0),
            ('other@s.whatsapp.net', 'else', 0, 700, 'https://example.com', 'video', 0);",
    )
    .expect("messages are stored");

    let shared = |kind, limit| -> Vec<String> {
        db::shared_in_chat(db, "chat@s.whatsapp.net", kind, limit)
            .expect("shared messages are read")
            .into_iter()
            .filter_map(|message| message.wire_id.map(|id| id.to_string()))
            .collect()
    };
    assert_eq!(shared(db::SharedKind::Media, 10), ["gif", "photo"]);
    assert_eq!(shared(db::SharedKind::Media, 1), ["gif"]);
    assert_eq!(shared(db::SharedKind::Files, 10), ["file"]);
    assert_eq!(shared(db::SharedKind::Links, 10), ["link"]);
}

#[test]
fn a_new_profile_picture_gives_back_the_file_it_replaces() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    let chat = "chat@s.whatsapp.net";

    let replace = |path| db::replace_avatar(db, chat, path, 500).expect("picture is saved");
    assert_eq!(replace(Some("/cache/one.jpg")), None);
    assert_eq!(replace(Some("/cache/one.jpg")), None);
    assert_eq!(
        replace(Some("/cache/two.jpg")).as_deref(),
        Some("/cache/one.jpg")
    );
    assert_eq!(replace(None).as_deref(), Some("/cache/two.jpg"));
    assert_eq!(replace(None), None);
}

#[test]
fn a_saved_contact_names_the_chat_that_had_another_name() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    add_messages_to_remove(db);
    let chat = "chat@s.whatsapp.net";
    db.execute("UPDATE chats SET name = 'Old name' WHERE jid = ?1", [chat])
        .expect("chat is renamed");

    db::save_contact_name(db, chat, " Lotte ").expect("contact is saved");

    let chats = db::load_chats(db).expect("chats are read");
    assert_eq!(chats[0].name.as_ref(), "Lotte");
    let contacts = db::load_contacts(db).expect("contacts are read");
    assert!(
        contacts
            .iter()
            .any(|(jid, name, _)| jid == chat && name == "Lotte")
    );
}

#[test]
fn drafts_survive_a_restart_until_they_are_blanked_or_their_chat_is_deleted() {
    let mut database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    database
        .connection()
        .execute_batch("DROP TABLE drafts; PRAGMA user_version = 0;")
        .expect("database looks like an older version");
    drop(database.connection.take());
    let chat = "chat@s.whatsapp.net";
    let other = "other@s.whatsapp.net";
    let older = db::open(&path).expect("database reopens");
    db::save_draft(&older, chat, "See").expect("draft is kept");
    db::save_draft(&older, chat, "See you\nat noon").expect("draft is replaced");
    db::save_draft(&older, other, "Hi").expect("draft is kept");
    drop(older);

    let db = db::open(&path).expect("database reopens");
    let mut drafts = db::load_drafts(&db).expect("drafts load");
    drafts.sort();
    assert_eq!(
        drafts,
        [
            (chat.to_string(), "See you\nat noon".to_string()),
            (other.to_string(), "Hi".to_string())
        ]
    );
    db::save_draft(&db, chat, "  \n").expect("blank text removes the draft");
    db::delete_chat(&db, other, i64::MAX, 0).expect("chat is deleted");
    assert!(db::load_drafts(&db).expect("drafts load").is_empty());
}

#[test]
fn a_database_from_before_numbered_migrations_keeps_its_messages() {
    let root = std::env::temp_dir().join(format!("kwebbol-db-unnumbered-{}", std::process::id()));
    let path = root.join("kwebbol/messages.db");
    std::fs::create_dir_all(root.join("kwebbol")).expect("folder is created");
    let old = Connection::open(&path).expect("old database opens");
    old.execute_batch(
        "CREATE TABLE chats (
             jid TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', is_group INTEGER NOT NULL DEFAULT 0,
             pinned INTEGER NOT NULL DEFAULT 0, muted INTEGER NOT NULL DEFAULT 0,
             unread INTEGER NOT NULL DEFAULT 0, last_ts INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE messages (
             chat TEXT NOT NULL, wire_id TEXT NOT NULL, sender TEXT NOT NULL DEFAULT '',
             sender_name TEXT NOT NULL DEFAULT '', from_me INTEGER NOT NULL, ts INTEGER NOT NULL,
             text TEXT NOT NULL DEFAULT '', media TEXT NOT NULL DEFAULT '', media_meta TEXT NOT NULL DEFAULT '',
             quote_id TEXT, quote_sender TEXT, quote_text TEXT, link_title TEXT, link_desc TEXT,
             link_domain TEXT, delivery INTEGER NOT NULL DEFAULT 1, PRIMARY KEY (chat, wire_id)
         );
         INSERT INTO chats (jid, name) VALUES ('chat@s.whatsapp.net', 'Lotte');
         INSERT INTO messages (chat, wire_id, from_me, ts, text)
         VALUES ('chat@s.whatsapp.net', 'old', 0, 100, 'see you at eight');
         PRAGMA user_version = 1234567890;",
    )
    .expect("old schema is written");
    drop(old);

    for _ in 0..2 {
        let db = db::open(&path).expect("database migrates");
        let kept: (String, i64, i64) = db
            .query_row(
                "SELECT m.text, m.expires, c.emptied FROM messages m JOIN chats c ON c.jid = m.chat",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("message is read");
        assert_eq!(kept, ("see you at eight".to_string(), 0, 0));
        let version: i32 = db
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("version is read");
        assert_eq!(version, 1);
    }
    std::fs::remove_dir_all(root).expect("temporary database directory is removed");
}

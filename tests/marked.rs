use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::NaiveDate;
use kwebbol::marked::{self, PinChange, PinFor};
use kwebbol::{db, search};
use rusqlite::{Connection, params};
use whatsapp_rust::waproto::protobuf::MessageField;
use whatsapp_rust::waproto::whatsapp as wa;

const CHAT: &str = "31612345678@s.whatsapp.net";
const NOW: i64 = 1_000_000;

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(0);

struct TemporaryDatabase {
    root: PathBuf,
    connection: Option<Connection>,
}

impl TemporaryDatabase {
    fn new() -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("kwebbol-marked-{}-{sequence}", std::process::id()));
        let connection =
            db::open(&root.join("kwebbol/messages.db")).expect("temporary database opens");
        connection
            .execute(
                "INSERT INTO chats (jid, name, last_ts) VALUES (?1, 'Lotte', 1)",
                [CHAT],
            )
            .expect("chat is stored");
        for (ts, wire_id, text) in [
            (1, "a", "first *note*\nsecond line"),
            (2, "b", "dinner"),
            (3, "c", "lunch"),
        ] {
            connection
                .execute(
                    "INSERT INTO messages (chat, wire_id, from_me, ts, text) VALUES (?1, ?2, 1, ?3, ?4)",
                    params![CHAT, wire_id, ts, text],
                )
                .expect("message is stored");
        }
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

fn change(wire_id: &str, at: i64, seconds: u32) -> PinChange {
    PinChange::new(wire_id.to_string(), at, seconds)
}

fn pinned(db: &Connection, now: i64) -> Vec<String> {
    marked::load_pins(db, CHAT, now)
        .expect("pins load")
        .into_iter()
        .map(|pin| pin.wire_id.to_string())
        .collect()
}

fn starred(db: &Connection) -> Vec<String> {
    db::load_thread(db, CHAT, db::THREAD_LIMIT)
        .expect("thread loads")
        .into_iter()
        .filter(|message| message.starred)
        .filter_map(|message| message.wire_id.map(|wire_id| wire_id.to_string()))
        .collect()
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
fn stars_show_on_messages_and_in_the_search() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    marked::set_star(db, CHAT, "a", true).expect("star is stored");
    marked::set_star(db, CHAT, "c", true).expect("star is stored");
    marked::set_star(db, "other@s.whatsapp.net", "b", true).expect("star is stored");
    assert_eq!(starred(db), ["a", "c"]);
    assert_eq!(find(db, "is:starred"), ["c", "a"]);
    assert_eq!(find(db, "-is:starred"), ["b"]);
    assert_eq!(find(db, "lunch is:starred"), ["c"]);

    marked::set_star(db, CHAT, "a", false).expect("star is removed");
    marked::note_star(db, CHAT, "a").expect("older star is read");
    marked::note_star(db, CHAT, "b").expect("older star is read");
    assert_eq!(starred(db), ["b", "c"]);
}

#[test]
fn the_last_pin_comes_first_and_ends_on_time() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    marked::save_pin(db, CHAT, &change("b", NOW, PinFor::Day.seconds())).expect("pin is stored");
    marked::save_pin(db, CHAT, &change("a", NOW + 10, PinFor::Week.seconds()))
        .expect("pin is stored");
    marked::save_pin(
        db,
        CHAT,
        &change("missing", NOW + 20, PinFor::Week.seconds()),
    )
    .expect("pin is stored");
    assert_eq!(pinned(db, NOW + 20), ["a", "b"]);
    assert_eq!(pinned(db, NOW + 86_400), ["a"]);
    let pins = marked::load_pins(db, CHAT, NOW + 20).expect("pins load");
    assert_eq!(pins[0].text.as_str(), "first note second line");
    assert_eq!(pins[0].ends, NOW + 10 + 604_800);

    marked::save_pin(db, CHAT, &change("a", NOW + 30, 0)).expect("message is unpinned");
    assert_eq!(pinned(db, NOW + 30), ["b"]);
    marked::note_pin(db, CHAT, &change("a", NOW + 10, 604_800)).expect("older pin is read");
    assert_eq!(pinned(db, NOW + 30), ["b"]);
    marked::note_pin(db, CHAT, &change("a", NOW + 40, 604_800)).expect("newer pin is read");
    assert_eq!(pinned(db, NOW + 40), ["a", "b"]);
}

#[test]
fn deleted_and_expired_messages_lose_their_star_and_pin() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    for wire_id in ["a", "b", "c"] {
        marked::set_star(db, CHAT, wire_id, true).expect("star is stored");
        marked::save_pin(db, CHAT, &change(wire_id, NOW, 604_800)).expect("pin is stored");
    }
    db::apply_revoke(db, CHAT, "a", false).expect("message is deleted");
    db.execute("UPDATE messages SET expires = 5 WHERE wire_id = 'b'", [])
        .expect("timer is stored");
    db::remove_expired(db, 10).expect("expired message is removed");
    assert_eq!(starred(db), ["c"]);
    assert_eq!(pinned(db, NOW), ["c"]);
    for table in ["stars", "pins"] {
        assert_eq!(count(db, table), 1, "{table} keeps only what is left");
    }
}

fn count(db: &Connection, table: &str) -> i64 {
    db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("rows are counted")
}

#[test]
fn logging_out_removes_stars_and_pins() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    marked::set_star(db, CHAT, "a", true).expect("star is stored");
    marked::save_pin(db, CHAT, &change("a", NOW, 604_800)).expect("pin is stored");
    db::clear_account(db).expect("account cleanup succeeds");
    assert_eq!((count(db, "stars"), count(db, "pins")), (0, 0));
}

#[test]
fn a_database_from_the_previous_version_gets_stars_and_pins() {
    let mut database = TemporaryDatabase::new();
    database
        .connection()
        .execute_batch("DROP TABLE stars; DROP TABLE pins; PRAGMA user_version = 1;")
        .expect("database looks like the previous version");
    drop(database.connection.take());
    database.connection =
        Some(db::open(&database.root.join("kwebbol/messages.db")).expect("database reopens"));
    let db = database.connection();
    assert!(starred(db).is_empty());
    marked::set_star(db, CHAT, "b", true).expect("star is stored");
    assert_eq!(starred(db), ["b"]);
    assert!(pinned(db, NOW).is_empty());
}

#[test]
fn stars_and_pins_follow_a_chat_to_its_phone_number() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    marked::set_star(db, "123@lid", "a", true).expect("star is stored");
    marked::save_pin(db, "123@lid", &change("a", NOW, 604_800)).expect("pin is stored");
    assert!(starred(db).is_empty());
    marked::follow_alias(db, "123@lid", CHAT).expect("rows move");
    assert_eq!(starred(db), ["a"]);
    assert_eq!(pinned(db, NOW), ["a"]);
}

fn pin_message(kind: wa::message::pin_in_chat_message::Type, seconds: Option<u32>) -> wa::Message {
    let mut key = wa::MessageKey::default();
    key.id = Some("a".to_string());
    let mut pin = wa::message::PinInChatMessage::default();
    pin.key = MessageField::some(key);
    pin.r#type = Some(kind);
    let mut context = wa::MessageContextInfo::default();
    context.message_add_on_duration_in_secs = seconds;
    let mut message = wa::Message::default();
    message.pin_in_chat_message = MessageField::some(pin);
    message.message_context_info = MessageField::some(context);
    message
}

#[test]
fn incoming_pins_are_read_with_their_length() {
    use wa::message::pin_in_chat_message::Type;

    let read = |kind, seconds| marked::read_pin(&pin_message(kind, seconds), None);
    assert_eq!(
        read(Type::PinForAll, Some(86_400)),
        Some(("a".to_string(), 86_400))
    );
    assert_eq!(
        read(Type::PinForAll, None),
        Some(("a".to_string(), 604_800))
    );
    assert_eq!(read(Type::UnpinForAll, Some(0)), Some(("a".to_string(), 0)));
    assert_eq!(marked::read_pin(&wa::Message::default(), None), None);

    let mut info = wa::WebMessageInfo::default();
    info.message_timestamp = Some(500);
    info.message = MessageField::some(pin_message(Type::PinForAll, Some(86_400)));
    assert_eq!(marked::pins_in_history(&info), [change("a", 500, 86_400)]);
}

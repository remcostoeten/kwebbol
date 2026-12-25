use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbol::{db, receipts};
use rusqlite::{Connection, params};

const GROUP: &str = "1203@g.us";
const LOTTE: &str = "31612345678@s.whatsapp.net";
const SAM: &str = "31687654321@s.whatsapp.net";

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(0);

struct TemporaryDatabase {
    root: PathBuf,
    connection: Option<Connection>,
}

impl TemporaryDatabase {
    fn new() -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "kwebbol-receipts-{}-{sequence}",
            std::process::id()
        ));
        let connection =
            db::open(&root.join("kwebbol/messages.db")).expect("temporary database opens");
        connection
            .execute(
                "INSERT INTO messages (chat, wire_id, from_me, ts, text) VALUES (?1, 'sent', 1, 1, 'hoi')",
                params![GROUP],
            )
            .expect("message is stored");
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

fn members() -> Vec<String> {
    vec![LOTTE.to_string(), SAM.to_string()]
}

fn blue(db: &Connection) -> bool {
    receipts::read_by_everyone(db, GROUP, "sent").expect("receipts are counted")
}

fn stored(db: &Connection) -> i64 {
    db.query_row("SELECT COUNT(*) FROM receipts", [], |row| row.get(0))
        .expect("receipts are counted")
}

#[test]
fn a_group_message_is_read_when_every_member_has_read_it() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    receipts::save_receipt(db, GROUP, "sent", LOTTE, 10, 10).expect("receipt is stored");
    assert!(!blue(db), "unknown members keep the ticks grey");
    assert!(receipts::needs_audience(db, GROUP, "sent").expect("audience is checked"));
    receipts::save_audience(db, GROUP, "sent", &members()).expect("audience is stored");
    assert!(!receipts::needs_audience(db, GROUP, "sent").expect("audience is checked"));
    assert!(!blue(db));
    receipts::save_receipt(db, GROUP, "sent", SAM, 11, 0).expect("delivery is stored");
    assert!(!blue(db));
    receipts::save_receipt(db, GROUP, "sent", SAM, 12, 12).expect("read is stored");
    assert!(blue(db));
    let delivered: i64 = db
        .query_row(
            "SELECT delivered_at FROM receipts WHERE person = ?1",
            [SAM],
            |row| row.get(0),
        )
        .expect("receipt is read");
    assert_eq!(delivered, 11);
}

#[test]
fn a_private_address_and_a_phone_number_are_one_person() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    receipts::save_audience(db, GROUP, "sent", &members()).expect("audience is stored");
    receipts::save_receipt(db, GROUP, "sent", LOTTE, 10, 10).expect("receipt is stored");
    receipts::save_receipt(db, GROUP, "sent", "123@lid", 11, 11).expect("receipt is stored");
    assert!(!blue(db));
    receipts::follow_alias(db, "123@lid", SAM).expect("rows move");
    assert!(blue(db));
    assert_eq!(stored(db), 2);
}

#[test]
fn receipts_leave_with_their_message_and_survive_an_upgrade() {
    let mut database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    database
        .connection()
        .execute_batch("DROP TABLE receipts; PRAGMA user_version = 0;")
        .expect("database looks like an older version");
    drop(database.connection.take());
    database.connection = Some(db::open(&path).expect("database reopens"));
    let db = database.connection();
    receipts::save_receipt(db, GROUP, "sent", LOTTE, 10, 0).expect("receipt is stored");
    db::delete_message(db, GROUP, "sent").expect("message is deleted");
    assert_eq!(stored(db), 0);
}

use std::path::PathBuf;

use chrono::{Duration, Local, NaiveDate, NaiveTime};
use kwebbol::db::{self, ChatPatch};
use kwebbol::model::unix_seconds;
use kwebbol::mute::{MuteFor, is_muted, mute_end, save_mute, until_label};
use rusqlite::Connection;

const CHAT: &str = "chat@s.whatsapp.net";

struct TemporaryDatabase {
    root: PathBuf,
}

impl TemporaryDatabase {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("kwebbol-menu-{}-{name}", std::process::id()));
        Self { root }
    }

    fn open(&self) -> Connection {
        db::open(&self.root.join("kwebbol/messages.db")).expect("temporary database opens")
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

fn add_chat(connection: &Connection) {
    connection
        .execute_batch(
            "INSERT INTO chats (jid, last_ts) VALUES ('chat@s.whatsapp.net', 200);
             INSERT INTO messages (chat, wire_id, from_me, ts, text)
             VALUES ('chat@s.whatsapp.net', 'first', 0, 100, 'hello'),
                    ('chat@s.whatsapp.net', 'second', 0, 150, 'are you there'),
                    ('chat@s.whatsapp.net', 'mine', 1, 200, 'yes');",
        )
        .expect("chat is stored");
}

fn mute_of(connection: &Connection) -> (bool, Option<i64>) {
    let chats = db::load_chats(connection).expect("chats are read");
    (chats[0].muted, chats[0].muted_until)
}

fn patch(muted: Option<bool>, muted_until: Option<i64>) -> ChatPatch {
    ChatPatch {
        jid: CHAT.to_string(),
        name: None,
        group: false,
        pinned: None,
        muted,
        unread: None,
        last_ts: None,
        archived: None,
        muted_until,
    }
}

fn at(days: i64, hour: u32) -> i64 {
    let monday = NaiveDate::from_ymd_opt(2026, 3, 2).expect("date exists");
    let time = NaiveTime::from_hms_opt(hour, 5, 0).expect("time exists");
    unix_seconds((monday + Duration::days(days)).and_time(time))
}

#[test]
fn mutes_end_after_the_chosen_time() {
    assert_eq!(MuteFor::EightHours.ends(1_000), Some(29_800));
    assert_eq!(MuteFor::Week.ends(1_000), Some(605_800));
    assert_eq!(MuteFor::Always.ends(1_000), None);
    assert!(is_muted(true, None, 1_000));
    assert!(is_muted(true, Some(1_001), 1_000));
    assert!(!is_muted(true, Some(1_000), 1_000));
    assert!(!is_muted(false, None, 1_000));
}

#[test]
fn the_phone_may_send_seconds_milliseconds_or_no_end() {
    assert_eq!(mute_end(1_800_000_000), Some(1_800_000_000));
    assert_eq!(mute_end(1_800_000_000_123), Some(1_800_000_000));
    assert_eq!(mute_end(-1), None);
    assert_eq!(mute_end(u64::MAX as i64), None);
}

#[test]
fn the_end_of_a_mute_reads_as_short_as_possible() {
    let now = at(0, 9);
    assert_eq!(until_label(at(0, 17), now), "Until 17:05");
    assert_eq!(until_label(at(1, 1), now), "Until tomorrow 01:05");
    assert_eq!(until_label(at(3, 9), now), "Until Thursday 09:05");
    assert_eq!(until_label(at(7, 9), now), "Until 9 Mar");
    assert_eq!(until_label(at(365, 9), now), "Until 2 Mar 2027");
}

#[test]
fn a_mute_keeps_its_end_and_is_over_after_it() {
    let database = TemporaryDatabase::new("mute");
    let connection = database.open();
    add_chat(&connection);
    let now = Local::now().timestamp();

    save_mute(&connection, CHAT, true, Some(now + 3_600)).expect("mute is stored");
    assert_eq!(mute_of(&connection), (true, Some(now + 3_600)));
    db::save_chat(&connection, &patch(None, None)).expect("chat is stored");
    assert_eq!(mute_of(&connection), (true, Some(now + 3_600)));

    db::save_chat(&connection, &patch(Some(true), Some(now - 1))).expect("chat is stored");
    assert_eq!(mute_of(&connection), (false, None));
    db::save_chat(&connection, &patch(Some(true), None)).expect("chat is stored");
    assert_eq!(mute_of(&connection), (true, None));
    save_mute(&connection, CHAT, false, None).expect("mute is stored");
    assert_eq!(mute_of(&connection), (false, None));
}

#[test]
fn a_mute_from_an_older_version_has_no_end() {
    let database = TemporaryDatabase::new("upgrade");
    let connection = database.open();
    add_chat(&connection);
    connection
        .execute_batch(
            "ALTER TABLE chats DROP COLUMN muted_until;
             UPDATE chats SET muted = 1;
             PRAGMA user_version = 0;",
        )
        .expect("database looks like an older version");
    drop(connection);

    assert_eq!(mute_of(&database.open()), (true, None));
}

#[test]
fn a_report_is_about_the_last_message_they_sent() {
    let database = TemporaryDatabase::new("report");
    let connection = database.open();
    add_chat(&connection);

    assert_eq!(
        db::last_received(&connection, CHAT),
        Some(("second".to_string(), 150))
    );
    assert_eq!(db::last_received(&connection, "other@s.whatsapp.net"), None);
}

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbol::db;
use kwebbol::stickers::{self, StickerFile};
use rusqlite::Connection;

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(0);

struct TemporaryDatabase {
    root: PathBuf,
    connection: Option<Connection>,
}

impl TemporaryDatabase {
    fn new() -> Self {
        let sequence = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "kwebbol-stickers-{}-{sequence}",
            std::process::id()
        ));
        let connection =
            db::open(&root.join("kwebbol/messages.db")).expect("temporary database opens");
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

fn file(sha: u8, direct_path: &str) -> StickerFile {
    StickerFile {
        sha: vec![sha; 32],
        direct_path: direct_path.to_string(),
        media_key: vec![9; 32],
        enc_sha: Some(vec![8; 32]),
        length: 100,
        mime: "image/webp".to_string(),
        width: 512,
        height: 512,
    }
}

fn hashes(found: Vec<stickers::Sticker>) -> Vec<u8> {
    found.iter().map(|sticker| sticker.file.sha[0]).collect()
}

#[test]
fn recent_and_favourite_stickers_keep_their_order_and_their_keys() {
    let database = TemporaryDatabase::new();
    let db = database.connection();
    for sha in [1, 2] {
        stickers::save_sticker(db, &file(sha, "/d"), None).expect("sticker is stored");
    }
    stickers::mark_used(db, &[1; 32], 10).expect("sticker is used");
    stickers::mark_used(db, &[2; 32], 20).expect("sticker is used");
    stickers::mark_used(db, &[2; 32], 5).expect("an older moment changes nothing");
    assert_eq!(hashes(stickers::recents(db).expect("recents load")), [2, 1]);

    stickers::set_favorite(db, &[1; 32], true, 30).expect("favourite is kept");
    stickers::save_sticker(db, &file(1, ""), Some("/cache/one.webp")).expect("file is added");
    let kept = stickers::favorites(db).expect("favourites load");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].file.direct_path, "/d");
    assert_eq!(kept[0].path.as_deref(), Some("/cache/one.webp"));

    stickers::forget_recent(db, &[2; 32], Some(15)).expect("a later use stays");
    assert_eq!(hashes(stickers::recents(db).expect("recents load")), [2, 1]);
    stickers::forget_recent(db, &[2; 32], None).expect("sticker is removed");
    assert_eq!(hashes(stickers::recents(db).expect("recents load")), [1]);
}

#[test]
fn a_received_sticker_can_be_kept_and_its_file_outlives_the_message() {
    let mut database = TemporaryDatabase::new();
    let path = database.root.join("kwebbol/messages.db");
    database
        .connection()
        .execute_batch("DROP TABLE stickers; PRAGMA user_version = 0;")
        .expect("database looks like an older version");
    drop(database.connection.take());
    database.connection = Some(db::open(&path).expect("database reopens"));
    let db = database.connection();
    db.execute(
        "INSERT INTO messages (chat, wire_id, from_me, ts, media, dl_path, dl_key, dl_sha, dl_len, local_path)
         VALUES ('chat@s.whatsapp.net', 'sticker', 0, 1, 'sticker', '/d', x'09', x'0707', 100, '/cache/s.webp')",
        [],
    )
    .expect("message is stored");
    let sha = stickers::keep_message_sticker(db, "chat@s.whatsapp.net", "sticker")
        .expect("sticker is copied")
        .expect("the message has a sticker");
    assert_eq!(sha, [7, 7]);
    let removed =
        db::delete_message(db, "chat@s.whatsapp.net", "sticker").expect("message is deleted");
    assert!(removed.files.is_empty());
    assert!(
        stickers::sticker(db, &sha)
            .expect("sticker loads")
            .is_some()
    );
}

#[test]
fn whatsapp_names_and_moments_are_understood() {
    let sha = vec![1, 171, 3];
    assert_eq!(
        stickers::sha_of(&stickers::filehash(&sha)),
        Some(sha.clone())
    );
    assert_eq!(stickers::sha_of("not base64!"), None);
    assert_eq!(stickers::file_stem(&sha), "01ab03");
    assert_eq!(stickers::millis(1_700_000_000), 1_700_000_000_000);
    assert_eq!(stickers::millis(1_700_000_000_000), 1_700_000_000_000);
    assert!(stickers::is_webp(b"RIFF\x00\x00\x00\x00WEBPVP8 "));
    assert!(!stickers::is_webp(b"GIF89a"));
}

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbel::security::{
    decrypt_media, encrypt_media, keyed_connection, migrate_media_cache, protect_database,
    read_media_file,
};
use rusqlite::{Connection, params};

static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);
const KEY: [u8; 32] = [9; 32];

struct TemporaryFolder(PathBuf);

impl TemporaryFolder {
    fn new() -> Self {
        let sequence = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("kwebbel-security-{}-{sequence}", std::process::id()));
        std::fs::create_dir_all(&root).expect("temporary folder is created");
        Self(root)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TemporaryFolder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("temporary folder is removed");
    }
}

fn plain_database(path: &Path) -> Connection {
    let plain = Connection::open(path).expect("plain database opens");
    plain
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA user_version = 7;
             CREATE TABLE private_data (value TEXT NOT NULL);",
        )
        .expect("plain table is created");
    plain
        .execute("INSERT INTO private_data VALUES (?1)", params!["retained"])
        .expect("plain row is created");
    plain
}

fn stored_value(database: &Connection) -> String {
    database
        .query_row("SELECT value FROM private_data", [], |row| row.get(0))
        .expect("row is readable")
}

#[test]
fn media_round_trip_and_authentication() {
    let encrypted = encrypt_media(b"private photo", &KEY).expect("media encrypts");
    assert_ne!(encrypted, b"private photo");
    assert_eq!(decrypt_media(&encrypted, &KEY).expect("media decrypts"), b"private photo");
    let mut modified = encrypted;
    let last = modified.len() - 1;
    modified[last] ^= 1;
    assert!(decrypt_media(&modified, &KEY).is_err());
}

#[test]
fn media_cache_is_encrypted_once() {
    let folder = TemporaryFolder::new();
    let photo = folder.path("photo.jpg");
    std::fs::write(&photo, b"private photo").expect("photo is written");
    migrate_media_cache(&folder.0, &KEY).expect("cache is encrypted");
    let sealed = std::fs::read(&photo).expect("photo is readable");
    assert_ne!(sealed, b"private photo");
    migrate_media_cache(&folder.0, &KEY).expect("cache stays encrypted");
    assert_eq!(std::fs::read(&photo).expect("photo is readable"), sealed);
    assert_eq!(read_media_file(&photo, &KEY).expect("photo decrypts"), b"private photo");
}

#[test]
fn plaintext_database_is_migrated_without_losing_rows() {
    let folder = TemporaryFolder::new();
    let path = folder.path("messages.db");
    drop(plain_database(&path));

    protect_database(&path, &KEY).expect("database migrates");

    let encrypted = keyed_connection(&path, &KEY).expect("encrypted database opens");
    assert_eq!(stored_value(&encrypted), "retained");
    let version: i64 = encrypted
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("version is readable");
    assert_eq!(version, 7);
    assert!(keyed_connection(&path, &[1; 32]).is_err());
    assert!(!folder.path("messages.db.plaintext.bak").exists());
    let bytes = std::fs::read(&path).expect("database file is readable");
    assert!(!bytes.windows(8).any(|window| window == b"retained"));
}

#[test]
fn database_in_use_by_another_window_is_left_alone() {
    let folder = TemporaryFolder::new();
    let path = folder.path("messages.db");
    let running = plain_database(&path);

    assert!(protect_database(&path, &KEY).is_err());

    running
        .execute("INSERT INTO private_data VALUES ('later')", [])
        .expect("the running window can still write");
    drop(running);
    protect_database(&path, &KEY).expect("database migrates once it is free");
    let encrypted = keyed_connection(&path, &KEY).expect("encrypted database opens");
    let rows: i64 = encrypted
        .query_row("SELECT count(*) FROM private_data", [], |row| row.get(0))
        .expect("rows are counted");
    assert_eq!(rows, 2);
}

#[test]
fn interrupted_migration_recovers_the_original() {
    let folder = TemporaryFolder::new();
    let path = folder.path("messages.db");
    drop(plain_database(&path));
    std::fs::rename(&path, folder.path("messages.db.plaintext.bak")).expect("migration is interrupted");

    protect_database(&path, &KEY).expect("database is recovered");

    let encrypted = keyed_connection(&path, &KEY).expect("encrypted database opens");
    assert_eq!(stored_value(&encrypted), "retained");
    assert!(!folder.path("messages.db.plaintext.bak").exists());
}

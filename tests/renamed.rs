use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbol::db;
use kwebbol::renamed::{former, move_app_folders};
use rusqlite::Connection;

static NEXT_HOME: AtomicU64 = AtomicU64::new(0);
const KEY: [u8; 32] = [5; 32];

struct TemporaryHome(PathBuf);

impl TemporaryHome {
    fn with_former_app() -> Self {
        let sequence = NEXT_HOME.fetch_add(1, Ordering::Relaxed);
        let home = Self(std::env::temp_dir().join(format!("kwebbol-renamed-{}-{sequence}", std::process::id())));
        let photo = former(&home.cache()).join("media/photo.jpg");
        std::fs::create_dir_all(photo.parent().expect("photo has a folder")).expect("cache is created");
        std::fs::write(&photo, b"photo").expect("photo is written");
        let messages = home.former_messages();
        messages
            .execute(
                "INSERT INTO messages (chat, wire_id, from_me, ts, text, local_path)
                 VALUES ('chat@s.whatsapp.net', 'photo', 0, 1, 'retained', ?1),
                        ('chat@s.whatsapp.net', 'sent', 1, 2, '', '/home/me/Pictures/kwebbel/cat.jpg')",
                [photo.to_string_lossy()],
            )
            .expect("messages are stored");
        home
    }

    fn data(&self) -> PathBuf {
        self.0.join("share/kwebbol")
    }

    fn cache(&self) -> PathBuf {
        self.0.join("cache/kwebbol")
    }

    fn former_messages(&self) -> Connection {
        db::open_secure(&former(&self.data()).join("messages.db"), &KEY).expect("former messages open")
    }
}

impl Drop for TemporaryHome {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("temporary home is removed");
    }
}

fn local_path(messages: &Connection, wire_id: &str) -> String {
    messages
        .query_row("SELECT local_path FROM messages WHERE wire_id = ?1", [wire_id], |row| row.get(0))
        .expect("message has a file")
}

#[test]
fn chats_and_downloads_move_along_with_the_name() {
    let home = TemporaryHome::with_former_app();
    move_app_folders(&home.data(), &home.cache(), Some(&KEY)).expect("folders move");
    assert!(!former(&home.data()).exists());
    assert!(!former(&home.cache()).exists());

    let messages = db::open_secure(&home.data().join("messages.db"), &KEY).expect("moved messages open");
    for _ in 0..2 {
        db::follow_media_folder(&messages, &former(&home.cache()), &home.cache()).expect("paths follow");
        let photo = local_path(&messages, "photo");
        assert_eq!(Path::new(&photo), home.cache().join("media/photo.jpg"));
        assert_eq!(std::fs::read(photo).expect("photo is found"), b"photo");
        assert_eq!(local_path(&messages, "sent"), "/home/me/Pictures/kwebbel/cat.jpg");
    }
}

#[test]
fn nothing_moves_while_the_former_app_is_open() {
    let home = TemporaryHome::with_former_app();
    let running = home.former_messages();
    assert!(move_app_folders(&home.data(), &home.cache(), Some(&KEY)).is_err());
    assert!(!home.data().exists());
    assert!(!home.cache().exists());
    drop(running);
    move_app_folders(&home.data(), &home.cache(), Some(&KEY)).expect("folders move once the app is closed");
    assert!(home.data().join("messages.db").exists());
}

#[test]
fn chats_stay_put_without_their_key() {
    let home = TemporaryHome::with_former_app();
    assert!(move_app_folders(&home.data(), &home.cache(), None).is_err());
    assert!(former(&home.data()).join("messages.db").exists());
    assert!(former(&home.cache()).exists());
}

#[test]
fn existing_chats_under_the_new_name_are_kept() {
    let home = TemporaryHome::with_former_app();
    drop(db::open_secure(&home.data().join("messages.db"), &KEY).expect("new messages open"));
    move_app_folders(&home.data(), &home.cache(), Some(&KEY)).expect("nothing to do");
    assert!(former(&home.data()).join("messages.db").exists());
    assert!(former(&home.cache()).exists());
}

#[test]
fn folders_made_at_startup_do_not_hold_back_the_chats() {
    let home = TemporaryHome::with_former_app();
    std::fs::create_dir_all(home.data()).expect("data folder exists");
    std::fs::create_dir_all(home.cache()).expect("cache folder exists");
    std::fs::write(home.data().join("running.sock"), b"").expect("socket stand-in is written");
    std::fs::write(home.cache().join("font-index"), b"new").expect("font index is written");
    std::fs::write(former(&home.data()).join("running.sock"), b"").expect("former socket stand-in is written");
    std::fs::write(former(&home.cache()).join("font-index"), b"old").expect("former font index is written");

    move_app_folders(&home.data(), &home.cache(), Some(&KEY)).expect("folders move");
    assert!(home.data().join("messages.db").exists());
    assert!(!former(&home.data()).exists());
    assert_eq!(std::fs::read(home.cache().join("media/photo.jpg")).expect("photo moved"), b"photo");
    assert_eq!(std::fs::read(home.cache().join("font-index")).expect("font index stays"), b"new");
}

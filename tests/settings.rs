use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbol::settings::{self, SIDEBAR_NARROWEST, SIDEBAR_RAIL, SIDEBAR_WIDEST, Settings, zoom_step};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temporary_root() -> PathBuf {
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("kwebbol-settings-{}-{sequence}", std::process::id()))
}

#[test]
fn settings_write_round_trips_through_the_atomic_file() {
    let root = temporary_root();
    let path = root.join("kwebbol/settings.json");
    let mut expected = Settings::default();
    expected.large_text = true;

    settings::save_to(&path, &expected).expect("settings save succeeds");
    let saved: Settings = serde_json::from_slice(&std::fs::read(&path).expect("settings exist"))
        .expect("settings parse");

    assert_eq!(saved, expected);
    std::fs::remove_dir_all(root).expect("temporary settings are removed");
}

#[test]
fn settings_write_returns_errors_without_replacing_the_target_directory() {
    let root = temporary_root();
    let path = root.join("kwebbol/settings.json");
    std::fs::create_dir_all(&path).expect("target directory is created");
    std::fs::write(path.join("keep"), b"preserve").expect("target content is created");

    assert!(settings::save_to(&path, &Settings::default()).is_err());
    assert_eq!(std::fs::read(path.join("keep")).expect("target is preserved"), b"preserve");
    std::fs::remove_dir_all(root).expect("temporary settings are removed");
}

#[test]
fn zoom_moves_in_steps_and_stops_at_the_ends() {
    assert_eq!(zoom_step(100, true), 110);
    assert_eq!(zoom_step(100, false), 90);
    assert_eq!(zoom_step(105, true), 110);
    assert_eq!(zoom_step(105, false), 100);
    assert_eq!(zoom_step(200, true), 200);
    assert_eq!(zoom_step(50, false), 50);
}

#[test]
fn chat_list_keeps_room_for_the_conversation() {
    let mut settings = Settings::default();
    assert_eq!(settings.sidebar_in(1280.), 340.);
    assert_eq!(settings.sidebar_in(960.), 296.);
    settings.drag_sidebar(500.);
    assert_eq!(settings.sidebar_in(1280.), 500.);
    assert_eq!(settings.sidebar_in(700.), 380.);
    assert_eq!(settings.sidebar_in(400.), SIDEBAR_NARROWEST);
}

#[test]
fn dragged_chat_list_snaps_to_pictures_and_back() {
    let mut settings = Settings::default();
    settings.drag_sidebar(900.);
    assert_eq!(settings.sidebar_width, Some(SIDEBAR_WIDEST));
    settings.drag_sidebar(200.);
    assert_eq!(settings.sidebar_in(1280.), SIDEBAR_NARROWEST);
    settings.drag_sidebar(120.);
    assert_eq!(settings.sidebar_in(1280.), SIDEBAR_RAIL);
    settings.sidebar_collapsed = false;
    assert_eq!(settings.sidebar_in(1280.), SIDEBAR_NARROWEST);
    settings.drag_sidebar(420.);
    assert_eq!(settings.sidebar_in(1280.), 420.);
}

#[test]
fn recent_emoji_are_unique_newest_first_and_limited() {
    let mut settings = Settings::default();
    for code in 0..20 {
        settings.remember_emoji(&code.to_string());
    }
    settings.remember_emoji("10");
    assert_eq!(settings.recent_emoji.len(), 16);
    assert_eq!(settings.recent_emoji[..3], ["10", "19", "18"]);
    assert_eq!(settings.recent_emoji.iter().filter(|emoji| *emoji == "10").count(), 1);
}

#[test]
fn shift_and_a_number_open_the_first_nine_chats_by_default() {
    let settings = Settings::default();
    for place in 1..=9 {
        assert_eq!(settings.shortcut(&format!("chat_{place}")), format!("shift-{place}"));
    }
}

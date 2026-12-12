use kwebbel::autostart::{entry, sync_at};

#[test]
fn login_entry_starts_the_program_in_the_tray() {
    assert!(entry("/usr/bin/kwebbel").contains("\nExec=\"/usr/bin/kwebbel\" --minimized\n"));
    assert!(entry("/opt/my apps/100%/kwebbel").contains("\nExec=\"/opt/my apps/100%%/kwebbel\" --minimized\n"));
}

#[test]
fn login_entry_follows_the_setting() {
    let root = std::env::temp_dir().join(format!("kwebbel-autostart-{}", std::process::id()));
    let path = root.join("autostart/kwebbel.desktop");

    sync_at(&path, "/usr/bin/kwebbel", false).expect("a missing entry is fine");
    sync_at(&path, "/usr/bin/kwebbel", true).expect("the entry is written");
    assert_eq!(std::fs::read_to_string(&path).expect("the entry exists"), entry("/usr/bin/kwebbel"));
    sync_at(&path, "/usr/bin/kwebbel", false).expect("the entry is removed");
    assert!(!path.exists());

    std::fs::remove_dir_all(root).expect("temporary files are removed");
}

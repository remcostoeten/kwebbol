use kwebbol::autostart::{entry, launch_agent, sync_at};

#[test]
fn login_entry_starts_the_program_in_the_tray() {
    assert!(entry("/usr/bin/kwebbol").contains("\nExec=\"/usr/bin/kwebbol\" --minimized\n"));
    assert!(entry("/opt/my apps/100%/kwebbol").contains("\nExec=\"/opt/my apps/100%%/kwebbol\" --minimized\n"));
}

#[test]
fn mac_login_item_starts_the_program_in_the_tray() {
    let text = launch_agent("/Applications/Chat & more/Kwebbol.app/Contents/MacOS/kwebbol");
    assert!(text.contains(
        "\t\t<string>/Applications/Chat &amp; more/Kwebbol.app/Contents/MacOS/kwebbol</string>\n\t\t<string>--minimized</string>\n"
    ));
    assert!(text.contains("<key>RunAtLoad</key>\n\t<true/>"));
}

#[test]
fn login_entry_follows_the_setting() {
    let root = std::env::temp_dir().join(format!("kwebbol-autostart-{}", std::process::id()));
    let path = root.join("autostart/kwebbol.desktop");

    let text = entry("/usr/bin/kwebbol");
    sync_at(&path, &text, false).expect("a missing entry is fine");
    sync_at(&path, &text, true).expect("the entry is written");
    assert_eq!(std::fs::read_to_string(&path).expect("the entry exists"), text);
    sync_at(&path, &text, false).expect("the entry is removed");
    assert!(!path.exists());

    std::fs::remove_dir_all(root).expect("temporary files are removed");
}

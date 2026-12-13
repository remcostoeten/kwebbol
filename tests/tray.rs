use kwebbol::settings::Settings;
use kwebbol::tray::{
    CallState, ConnectionState, IconState, NotificationSnooze, Snapshot, UnreadChat,
    cached_pixmap, chat_menu_label, escape_mnemonic, truncate,
};

#[test]
fn icon_state_prioritises_calls_then_offline_then_unread() {
    let mut snapshot = Snapshot {
        notifications: true,
        linked: true,
        ..Default::default()
    };
    assert_eq!(snapshot.icon_state(), IconState::Normal);
    assert!(!snapshot.needs_attention());

    snapshot.unread = 2;
    assert_eq!(snapshot.icon_state(), IconState::Alert);
    assert!(snapshot.needs_attention());

    snapshot.connection = ConnectionState::Connecting;
    assert_eq!(snapshot.icon_state(), IconState::Offline);

    snapshot.connection = ConnectionState::NotLinked;
    assert_eq!(snapshot.icon_state(), IconState::Offline);

    snapshot.connection = ConnectionState::Syncing(Some(45));
    assert_eq!(snapshot.icon_state(), IconState::Alert);

    snapshot.call = Some(CallState::Ringing {
        name: "Lotte".into(),
        video: false,
    });
    assert_eq!(snapshot.icon_state(), IconState::InCall);
    assert!(snapshot.needs_attention());

    snapshot.call = Some(CallState::Active {
        name: "Lotte".into(),
        muted: false,
    });
    assert_eq!(snapshot.icon_state(), IconState::InCall);

    snapshot.call = Some(CallState::Active {
        name: "Lotte".into(),
        muted: true,
    });
    assert_eq!(snapshot.icon_state(), IconState::InCallMuted);
}

#[test]
fn tooltip_includes_unread_chats_and_respects_preview_setting() {
    let mut snapshot = Snapshot {
        unread: 5,
        unread_chats: vec![
            UnreadChat {
                id: "1".into(),
                name: "Lotte".into(),
                unread: 2,
                preview: Some("Donderdag koffie?".into()),
            },
            UnreadChat {
                id: "2".into(),
                name: "Bram".into(),
                unread: 1,
                preview: Some("Zie je zo".into()),
            },
        ],
        notifications: true,
        notification_previews: true,
        linked: true,
        ..Default::default()
    };

    let with_previews = snapshot.tooltip_description(1_765_000_000);
    assert!(with_previews.contains("5 unread chats"));
    assert!(with_previews.contains("Lotte (2): Donderdag koffie?"));
    assert!(with_previews.contains("Bram: Zie je zo"));
    assert!(with_previews.contains("+ 3 more"));

    snapshot.notification_previews = false;
    let hidden_previews = snapshot.tooltip_description(1_765_000_000);
    assert!(hidden_previews.contains("Lotte (2)"));
    assert!(hidden_previews.contains("Bram"));
    assert!(!hidden_previews.contains("Donderdag koffie?"));
    assert!(!hidden_previews.contains("Zie je zo"));
}

#[test]
fn tooltip_and_menu_show_connection_call_window_and_snooze_state() {
    let now = 1_765_000_000;
    let until = NotificationSnooze::Hour1.ends(now).expect("timed snooze has end time");
    let snapshot = Snapshot {
        notifications: true,
        notifications_muted_until: Some(until),
        window_active: true,
        linked: true,
        connection: ConnectionState::Syncing(Some(60)),
        call: Some(CallState::Active {
            name: "Lotte".into(),
            muted: true,
        }),
        ..Default::default()
    };

    assert_eq!(snapshot.window_action_label(), "Hide Kwebbol");
    assert!(snapshot.notifications_menu_label(now).starts_with("Notifications (Until "));
    assert!(!snapshot.notifications_enabled(now));
    assert!(snapshot.notifications_enabled(until));
    assert_eq!(snapshot.notifications_menu_label(until), "Notifications");

    let tooltip = snapshot.tooltip_description(now);
    assert!(tooltip.contains("In call with Lotte (muted)"));
    assert!(tooltip.contains("Syncing history (60%)"));
    assert!(tooltip.contains("Notifications muted (Until "));
}

#[test]
fn notification_snooze_settings_expire_and_toggle_cleanly() {
    let now = 1_765_000_000;
    let mut settings = Settings::default();
    assert!(settings.notifications_enabled(now));

    let end_15 = NotificationSnooze::Minutes15.ends(now).unwrap();
    assert_eq!(end_15 - now, 15 * 60);
    let end_tomorrow = NotificationSnooze::UntilTomorrow.ends(now).unwrap();
    assert!(end_tomorrow > now);
    assert_eq!(NotificationSnooze::Off.ends(now), None);

    settings.notifications_muted_until = Some(end_15);
    assert!(!settings.notifications_enabled(now));
    assert_eq!(settings.snooze_until(now), Some(end_15));
    assert!(!settings.clear_expired_snooze(now));

    assert!(settings.notifications_enabled(end_15));
    assert!(settings.clear_expired_snooze(end_15));
    assert_eq!(settings.notifications_muted_until, None);

    settings.notifications_muted_until = Some(end_15);
    settings.toggle_notifications(now);
    assert!(settings.notifications_enabled(now));
    assert_eq!(settings.notifications_muted_until, None);

    settings.toggle_notifications(now);
    assert!(!settings.notifications_enabled(now));
    assert!(!settings.notifications);
}

#[test]
fn tray_pixmaps_are_cached_and_distinct_per_state() {
    let first = cached_pixmap(32, IconState::Normal);
    let second = cached_pixmap(32, IconState::Normal);
    assert!(std::ptr::eq(first.as_ptr(), second.as_ptr()));
    assert_eq!(first.len(), 32 * 32 * 4);

    let alert = cached_pixmap(32, IconState::Alert);
    let offline = cached_pixmap(32, IconState::Offline);
    let in_call = cached_pixmap(32, IconState::InCall);
    let muted = cached_pixmap(32, IconState::InCallMuted);

    assert_ne!(first, alert);
    assert_ne!(first, offline);
    assert_ne!(alert, in_call);
    assert_ne!(in_call, muted);
}

#[test]
fn labels_truncate_and_escape_mnemonics() {
    let chat = UnreadChat {
        id: "1".into(),
        name: "team_alpha".into(),
        unread: 3,
        preview: None,
    };
    assert_eq!(chat_menu_label(&chat), "team_alpha (3)");
    assert_eq!(escape_mnemonic(&chat_menu_label(&chat)), "team__alpha (3)");
    assert_eq!(truncate("one\n  two\tthree", 10), "one two t…");
    assert_eq!(truncate("short", 10), "short");
}

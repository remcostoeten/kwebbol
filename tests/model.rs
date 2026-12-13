use kwebbol::model::{Delivery, HistorySync, Media, Message, Sender, now, timer_label};

#[test]
fn history_sync_stops_once_it_is_finished() {
    let mut sync = HistorySync::default();
    assert_eq!(sync.running(), None);
    sync.update(None);
    assert_eq!(sync.running(), Some(None));
    sync.finish();
    assert_eq!(sync.running(), None);
}

#[test]
fn history_sync_stops_at_a_hundred_percent() {
    let mut sync = HistorySync::default();
    sync.update(Some(40));
    assert_eq!(sync.running(), Some(Some(40)));
    sync.update(Some(100));
    assert_eq!(sync.running(), None);
}

#[test]
fn history_sync_gives_up_only_when_nothing_new_arrived() {
    let mut sync = HistorySync::default();
    let first = sync.update(Some(40));
    let second = sync.update(Some(60));
    sync.give_up(first);
    assert_eq!(sync.running(), Some(Some(60)));
    sync.give_up(second);
    assert_eq!(sync.running(), None);
}

fn message(text: &str, media: Media) -> Message {
    Message {
        id: 1,
        wire_id: Some("ABC".into()),
        sender: Sender::Me,
        sender_jid: None,
        sent_at: now(),
        text: text.to_string().into(),
        media,
        link: None,
        quote: None,
        delivery: Delivery::Sent,
        attachment: None,
        edited: false,
        revoked: false,
        reactions: Vec::new(),
        mentions: Vec::new(),
        starred: false,
    }
}

#[test]
fn text_and_files_can_be_forwarded() {
    assert!(message("hello", Media::None).can_forward());
    assert!(message("", Media::Photo).can_forward());
    assert!(message("", Media::Video { seconds: 3, gif: false }).can_forward());
}

#[test]
fn unsent_deleted_and_empty_messages_cannot_be_forwarded() {
    assert!(!message("", Media::None).can_forward());
    assert!(!message("", Media::Sticker).can_forward());
    assert!(!message("", Media::ViewOnce("View once photo".into())).can_forward());
    let mut unsent = message("hello", Media::None);
    unsent.wire_id = None;
    assert!(!unsent.can_forward());
    let mut deleted = message("hello", Media::None);
    deleted.revoked = true;
    assert!(!deleted.can_forward());
}

#[test]
fn disappearing_timers_read_as_whatsapp_shows_them() {
    assert_eq!(timer_label(86_400), "24 hours");
    assert_eq!(timer_label(604_800), "7 days");
    assert_eq!(timer_label(7_776_000), "90 days");
    assert_eq!(timer_label(3_600), "1 hour");
    assert_eq!(timer_label(90), "2 minutes");
}

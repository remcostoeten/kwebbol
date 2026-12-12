use kwebbol::model::HistorySync;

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

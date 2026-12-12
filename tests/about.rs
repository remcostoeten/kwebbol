use std::collections::HashSet;

use kwebbel::about::{Coverage, FEATURES, features, releases};

#[test]
fn newest_release_is_this_version() {
    let releases = releases();
    assert_eq!(releases[0].version, env!("CARGO_PKG_VERSION"));
    assert!(releases.iter().all(|release| !release.changes.is_empty()));
    assert!(releases.iter().all(|release| release.date.len() == 10));
}

#[test]
fn every_feature_is_listed_once_in_a_filled_group() {
    let names: HashSet<_> = FEATURES.iter().map(|feature| feature.name).collect();
    assert_eq!(names.len(), FEATURES.len());
    let grouped: usize = Coverage::ALL.into_iter().map(|coverage| features(coverage).count()).sum();
    assert_eq!(grouped, FEATURES.len());
    assert!(Coverage::ALL.into_iter().all(|coverage| features(coverage).next().is_some()));
}

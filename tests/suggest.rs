use chrono::NaiveDate;
use kwebbol::search::{Key, parse};
use kwebbol::suggest::{Names, menu, suggest};

fn names() -> Names {
    Names {
        chats: vec!["Family chat".into(), "Lotte".into(), "Groups".into()],
        private: vec!["Lotte".into()],
        people: vec!["Lotte".into(), "me".into(), "The \"Boss\" (work)".into()],
    }
}

fn inserts(text: &str) -> Vec<String> {
    let today = NaiveDate::from_ymd_opt(2026, 3, 18).expect("valid date");
    suggest(text, text.len(), names, today)
        .map(|found| {
            found
                .choices
                .into_iter()
                .map(|choice| choice.insert)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_filter_lists_matching_values() {
    assert_eq!(inserts("in:fam"), ["\"Family chat\""]);
    assert_eq!(inserts("in:\"family c"), ["\"Family chat\""]);
    assert_eq!(inserts("dinner -from:lot"), ["Lotte"]);
    assert_eq!(inserts("to:"), ["Lotte"]);
    assert_eq!(inserts("has:ph"), ["photo"]);
    assert_eq!(inserts("is:un"), ["unanswered"]);
    assert_eq!(inserts("is:st"), ["starred"]);
    assert_eq!(inserts("sort:"), ["newest", "oldest"]);
    assert!(inserts("in:\"Family chat\"").is_empty());
    assert!(inserts("file:invoice").is_empty());
    assert!(inserts("dinner").is_empty());
}

#[test]
fn names_that_look_like_a_value_are_quoted() {
    assert!(inserts("in:groups").contains(&"\"Groups\"".to_string()));
    assert_eq!(inserts("from:me"), ["me", "\"me\""]);
    assert_eq!(inserts("from:boss"), ["\"(work)\""]);
}

#[test]
fn dates_narrow_from_year_to_day() {
    assert!(inserts("during:last").contains(&"last-week".to_string()));
    assert_eq!(inserts("after:mar"), ["march"]);
    assert!(inserts("on:2026").contains(&"2026-01".to_string()));
    let days = inserts("on:2026-02-");
    assert_eq!(days.len(), 28);
    assert_eq!(days[0], "2026-02-01");
}

#[test]
fn every_suggestion_is_a_valid_search() {
    for filter in menu() {
        assert!(
            parse(&filter.note.replace(" or ", " ")).is_ok(),
            "{}",
            filter.note
        );
        if filter.insert.ends_with(':') {
            let values = inserts(&filter.insert);
            assert!(!values.is_empty(), "{}", filter.insert);
            for value in values {
                let text = format!("{}{value}", filter.insert);
                assert!(parse(&text).is_ok(), "{text}");
            }
        }
    }
    assert_eq!(
        suggest("has:", 4, names, NaiveDate::default()).map(|found| found.key),
        Some(Key::Has)
    );
}

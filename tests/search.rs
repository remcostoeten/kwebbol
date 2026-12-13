use chrono::NaiveDate;
use kwebbol::search::{
    Content, Filter, Key, Node, Period, Person, Place, Query, Sort, State, excerpt, find_folded, fold, labels,
    parse, value_at,
};
use rusqlite::types::Value;

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
}

fn node(text: &str) -> Node {
    parse(text)
        .expect("search parses")
        .node
        .expect("search has a condition")
}

fn text(word: &str) -> Node {
    Node::Text(word.to_string())
}

fn not(inner: Node) -> Node {
    Node::Not(Box::new(inner))
}

fn filter(filter: Filter) -> Node {
    Node::Filter(filter)
}

fn error(text: &str) -> String {
    parse(text).expect_err("search is refused").message
}

fn seconds_since_epoch(day: NaiveDate) -> i64 {
    day.and_hms_opt(0, 0, 0)
        .expect("midnight")
        .and_utc()
        .timestamp()
}

#[test]
fn plain_words_must_all_match() {
    assert_eq!(node("dinner"), text("dinner"));
    assert_eq!(
        node("  dinner   plans "),
        Node::All(vec![text("dinner"), text("plans")])
    );
    assert!(parse("dinner plans").expect("search parses").is_plain());
    assert_eq!(parse("").expect("search parses"), Query::default());
    assert_eq!(parse("   ").expect("search parses").node, None);
}

#[test]
fn quotes_keep_a_phrase_together() {
    assert_eq!(node("\"see you tomorrow\""), text("see you tomorrow"));
    assert_eq!(
        node("note \"it's 100%\""),
        Node::All(vec![text("note"), text("it's 100%")])
    );
    assert_eq!(node("\"\" dinner"), text("dinner"));
}

#[test]
fn a_minus_leaves_out_a_word_filter_or_group() {
    assert_eq!(
        node("dinner -friday"),
        Node::All(vec![text("dinner"), not(text("friday"))])
    );
    assert_eq!(
        node("-in:work"),
        not(filter(Filter::In(Place::Chat("work".into()))))
    );
    assert_eq!(
        node("dinner -(friday OR saturday)"),
        Node::All(vec![
            text("dinner"),
            not(Node::Any(vec![text("friday"), text("saturday")]))
        ])
    );
    assert_eq!(node("e-mail"), text("e-mail"));
    assert_eq!(node("--x"), not(not(text("x"))));
}

#[test]
fn or_and_brackets_group_alternatives() {
    assert_eq!(
        node("dinner (friday OR saturday)"),
        Node::All(vec![
            text("dinner"),
            Node::Any(vec![text("friday"), text("saturday")])
        ])
    );
    assert_eq!(
        node("a b OR c"),
        Node::Any(vec![Node::All(vec![text("a"), text("b")]), text("c")])
    );
    assert_eq!(
        node("cats or dogs"),
        Node::All(vec![text("cats"), text("or"), text("dogs")])
    );
    assert_eq!(
        node("((a OR b) (c OR -d))"),
        Node::All(vec![
            Node::Any(vec![text("a"), text("b")]),
            Node::Any(vec![text("c"), not(text("d"))]),
        ])
    );
}

#[test]
fn filters_read_their_values() {
    assert_eq!(
        node("in:family from:lotte has:photo"),
        Node::All(vec![
            filter(Filter::In(Place::Chat("family".into()))),
            filter(Filter::From(Person::Named("lotte".into()))),
            filter(Filter::Has(Content::Photo)),
        ])
    );
    assert_eq!(node("from:me"), filter(Filter::From(Person::Me)));
    assert_eq!(
        node("from:\"me\""),
        filter(Filter::From(Person::Named("me".into())))
    );
    assert_eq!(
        node("in:\"Family chat\""),
        filter(Filter::In(Place::Chat("Family chat".into())))
    );
    assert_eq!(node("IN:Groups"), filter(Filter::In(Place::Groups)));
    assert_eq!(node("in:private"), filter(Filter::In(Place::Private)));
    assert_eq!(node("in:archived"), filter(Filter::In(Place::Archived)));
    assert_eq!(node("in:pinned"), filter(Filter::In(Place::Pinned)));
    assert_eq!(node("in:unread"), filter(Filter::In(Place::Unread)));
    assert_eq!(node("to:lotte"), filter(Filter::To("lotte".into())));
    assert_eq!(node("has:links"), filter(Filter::Has(Content::Link)));
    assert_eq!(node("has:voice"), filter(Filter::Has(Content::Voice)));
    assert_eq!(node("has:reaction"), filter(Filter::Has(Content::Reaction)));
    assert_eq!(node("has:quote"), filter(Filter::Has(Content::Quote)));
    assert_eq!(node("file:.pdf"), filter(Filter::File("pdf".into())));
    assert_eq!(node("is:edited"), filter(Filter::Is(State::Edited)));
    assert_eq!(node("is:unanswered"), filter(Filter::Is(State::Unanswered)));
    assert_eq!(node("is:starred"), filter(Filter::Is(State::Starred)));
    assert_eq!(node("longer:2m"), filter(Filter::Longer(120)));
    assert_eq!(node("longer:1m30s"), filter(Filter::Longer(90)));
    assert_eq!(node("longer:45"), filter(Filter::Longer(45)));
    assert_eq!(
        node("at:22:00-06:00"),
        filter(Filter::At {
            from: 22 * 60,
            to: 6 * 60
        })
    );
    assert_eq!(
        node("at:9"),
        filter(Filter::At {
            from: 9 * 60,
            to: 10 * 60
        })
    );
    assert_eq!(
        node("at:23:30"),
        filter(Filter::At {
            from: 23 * 60 + 30,
            to: 30
        })
    );
    assert_eq!(
        node("after:2026-01-01"),
        filter(Filter::After(Period::Day(day(2026, 1, 1))))
    );
    assert_eq!(
        node("before:2026-03"),
        filter(Filter::Before(Period::YearMonth(2026, 3)))
    );
    assert_eq!(
        node("on:2026-03-14"),
        filter(Filter::Within(Period::Day(day(2026, 3, 14))))
    );
    assert_eq!(
        node("during:last-week"),
        filter(Filter::Within(Period::LastWeek))
    );
    assert_eq!(
        node("during:March"),
        filter(Filter::Within(Period::Month(3)))
    );
    assert_eq!(node("during:mar"), filter(Filter::Within(Period::Month(3))));
    assert_eq!(
        node("during:2025"),
        filter(Filter::Within(Period::Year(2025)))
    );
}

#[test]
fn words_with_a_colon_that_is_not_a_filter_stay_words() {
    assert_eq!(node("https://example.com"), text("https://example.com"));
    assert_eq!(node("10:30"), text("10:30"));
}

#[test]
fn the_same_filter_twice_means_either_one() {
    assert_eq!(
        node("in:family in:work"),
        Node::Any(vec![
            filter(Filter::In(Place::Chat("family".into()))),
            filter(Filter::In(Place::Chat("work".into()))),
        ])
    );
    assert_eq!(
        node("-in:family -in:work"),
        Node::All(vec![
            not(filter(Filter::In(Place::Chat("family".into())))),
            not(filter(Filter::In(Place::Chat("work".into())))),
        ])
    );
    assert_eq!(
        node("after:2026-01-01 before:2026-02-01"),
        Node::All(vec![
            filter(Filter::After(Period::Day(day(2026, 1, 1)))),
            filter(Filter::Before(Period::Day(day(2026, 2, 1)))),
        ])
    );
}

#[test]
fn sort_changes_the_order_and_not_the_condition() {
    let query = parse("dinner sort:oldest").expect("search parses");
    assert_eq!(query.sort, Sort::Oldest);
    assert_eq!(query.node, Some(text("dinner")));
    assert!(!query.is_plain());
    assert_eq!(parse("dinner").expect("search parses").sort, Sort::Newest);
}

#[test]
fn mistakes_are_pointed_out() {
    assert_eq!(parse("dinner (friday").expect_err("refused").at, 7..8);
    assert_eq!(parse("dinner)").expect_err("refused").at, 6..7);
    assert_eq!(parse("\"see you").expect_err("refused").at, 0..8);
    assert_eq!(error("dinner (friday"), "Add the closing bracket.");
    assert_eq!(
        error("dinner)"),
        "This closing bracket has no opening bracket."
    );
    assert_eq!(error("\"see you"), "Add the closing quote.");
    assert_eq!(error("()"), "Type something between the brackets.");
    assert_eq!(error("OR dinner"), "Type something before OR.");
    assert_eq!(error("dinner OR"), "Type something after OR.");
    assert_eq!(error("dinner -"), "Type what to leave out after -.");
    assert_eq!(error("in:"), "Type a chat after in:");
    assert_eq!(error("has:"), "Type a kind such as photo after has:");
    assert!(error("has:smell").starts_with("has:smell is not known."));
    assert!(error("on:2026-02-30").starts_with("on:2026-02-30 is not known."));
    assert!(error("after:yesteryear").starts_with("after:yesteryear is not known."));
    assert!(error("at:25:00").starts_with("at:25:00 is not known."));
    assert!(error("at:10-10").starts_with("at:10-10 is not known."));
    assert!(error("is:happy").starts_with("is:happy is not known."));
    assert!(error("longer:soon").starts_with("longer:soon is not known."));
    assert!(error("longer:2x").starts_with("longer:2x is not known."));
    assert!(error("sort:random").starts_with("sort:random is not known."));
    assert!(error("file:.").starts_with("file:. is not known."));
}

#[test]
fn capitals_and_accents_make_no_difference() {
    assert_eq!(fold("Café"), "cafe");
    assert_eq!(fold("ÉÈÊËéèêë"), "eeeeeeee");
    assert_eq!(fold("Straße"), "strasse");
    assert_eq!(fold("Cafe\u{301}"), "cafe");
    assert_eq!(fold("Łódź Ñandú Øre"), "lodz nandu ore");
    assert_eq!(fold("👍 ok"), "👍 ok");
    assert_eq!(find_folded("Lunch at the Café", &["CAFE"]), [13..18]);
    assert_eq!(find_folded("Ça va, très bien", &["tres"]), [8..13]);
    assert_eq!(find_folded("Straße Ende", &["ende"]), [8..12]);
    assert!(find_folded("Nothing here", &["else"]).is_empty());
    assert_eq!(find_folded("a banana", &["an", "nan"]), [3..7]);
    assert!(find_folded("Anything", &[""]).is_empty());
}

#[test]
fn periods_count_from_today() {
    let today = day(2026, 3, 18);
    assert_eq!(
        Period::Today.days(today),
        (day(2026, 3, 18), day(2026, 3, 19))
    );
    assert_eq!(
        Period::Yesterday.days(today),
        (day(2026, 3, 17), day(2026, 3, 18))
    );
    assert_eq!(
        Period::ThisWeek.days(today),
        (day(2026, 3, 16), day(2026, 3, 23))
    );
    assert_eq!(
        Period::LastWeek.days(today),
        (day(2026, 3, 9), day(2026, 3, 16))
    );
    assert_eq!(
        Period::LastMonth.days(today),
        (day(2026, 2, 1), day(2026, 3, 1))
    );
    assert_eq!(
        Period::LastMonth.days(day(2026, 1, 5)),
        (day(2025, 12, 1), day(2026, 1, 1))
    );
    assert_eq!(
        Period::Month(3).days(today),
        (day(2026, 3, 1), day(2026, 4, 1))
    );
    assert_eq!(
        Period::Month(12).days(today),
        (day(2025, 12, 1), day(2026, 1, 1))
    );
    assert_eq!(
        Period::Year(2025).days(today),
        (day(2025, 1, 1), day(2026, 1, 1))
    );
    assert_eq!(
        Period::Day(day(2024, 2, 29)).days(today),
        (day(2024, 2, 29), day(2024, 3, 1))
    );
}

#[test]
fn every_typed_value_is_a_parameter() {
    let today = day(2026, 3, 18);
    let sql = parse("\"100% it's\" -in:\"O'Brien\" after:2026-01-01")
        .expect("search parses")
        .to_sql(today, seconds_since_epoch)
        .expect("search has a condition");
    assert!(!sql.clause.contains("100%"));
    assert!(!sql.clause.contains("O'Brien"));
    assert!(!sql.clause.contains("o'brien"));
    assert_eq!(
        sql.params,
        vec![
            Value::Text("100% it's".into()),
            Value::Text("o'brien".into()),
            Value::Integer(seconds_since_epoch(day(2026, 1, 1))),
        ]
    );
    assert_eq!(sql.clause.matches('?').count(), sql.params.len());
    assert!(sql.clause.starts_with("m.revoked = 0 AND ("));
}

#[test]
fn names_with_digits_also_match_phone_numbers() {
    let sql = parse("from:+31 612")
        .expect("search parses")
        .to_sql(day(2026, 3, 18), seconds_since_epoch)
        .expect("search has a condition");
    assert!(sql.params.contains(&Value::Text("31".into())));
    assert_eq!(sql.clause.matches('?').count(), sql.params.len());
}

#[test]
fn deleted_messages_are_left_out_unless_asked_for() {
    let today = day(2026, 3, 18);
    let asked = parse("is:deleted")
        .expect("search parses")
        .to_sql(today, seconds_since_epoch);
    assert!(
        !asked
            .expect("condition")
            .clause
            .starts_with("m.revoked = 0")
    );
    let excluded = parse("-is:deleted")
        .expect("search parses")
        .to_sql(today, seconds_since_epoch);
    assert!(
        excluded
            .expect("condition")
            .clause
            .starts_with("m.revoked = 0")
    );
    assert_eq!(
        parse("sort:oldest")
            .expect("search parses")
            .to_sql(today, seconds_since_epoch),
        None
    );
}

#[test]
fn the_terms_are_the_wanted_words() {
    assert_eq!(parse("-friday dinner").expect("parses").terms(), ["dinner"]);
    assert_eq!(parse("in:work (cake OR pie)").expect("parses").terms(), ["cake", "pie"]);
    assert!(parse("from:me").expect("parses").terms().is_empty());
}

#[test]
fn words_of_three_characters_use_the_index() {
    let words = |text: &str| {
        parse(text)
            .expect("search parses")
            .to_sql(day(2026, 3, 18), seconds_since_epoch)
            .and_then(|sql| sql.words)
    };
    assert_eq!(words("Café").as_deref(), Some("\"cafe\""));
    assert_eq!(words("\"see you\" in:work").as_deref(), Some("(\"see you\")"));
    assert_eq!(words("dinner to -friday").as_deref(), Some("(\"dinner\")"));
    assert_eq!(words("dinner OR lunch").as_deref(), Some("(\"dinner\" OR \"lunch\")"));
    assert_eq!(words("dinner OR to"), None);
    assert_eq!(words("to"), None);
    assert_eq!(words("from:me"), None);
}

#[test]
fn dates_limit_the_index() {
    let sql = parse("dinner after:2026-01-01 before:2026-03-01")
        .expect("search parses")
        .to_sql(day(2026, 3, 18), seconds_since_epoch)
        .expect("search has a condition");
    assert_eq!(sql.since, Some(seconds_since_epoch(day(2026, 1, 1))));
    assert_eq!(sql.until, Some(seconds_since_epoch(day(2026, 3, 1))));
    let sql = parse("dinner -after:2026-01-01")
        .expect("search parses")
        .to_sql(day(2026, 3, 18), seconds_since_epoch)
        .expect("search has a condition");
    assert_eq!((sql.since, sql.until), (None, None));
}

#[test]
fn a_date_before_the_stored_history_is_noticed() {
    let reaches = |text: &str| {
        parse(text)
            .expect("search parses")
            .reaches_before(day(2026, 1, 10), day(2026, 3, 18))
    };
    assert!(reaches("dinner after:2025"));
    assert!(reaches("before:2026-02-01"));
    assert!(reaches("during:january"));
    assert!(!reaches("during:last-month"));
    assert!(!reaches("dinner"));
    assert!(!reaches("-after:2025"));
}

#[test]
fn finished_filters_become_labels() {
    let shown = |text: &str| {
        labels(text)
            .into_iter()
            .map(|label| (text[label.range].to_string(), label.name, label.excluded))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown("dinner -from:lotte in:\"Family chat\" has:pho"),
        [
            ("-from:lotte".to_string(), "not from lotte".to_string(), true),
            ("in:\"Family chat\"".to_string(), "in Family chat".to_string(), false),
        ]
    );
    assert_eq!(shown("sort:oldest ")[0].1, "oldest first");
    assert!(shown("has:nothing ").is_empty());
    assert_eq!(shown("from:me in:\"Fam").len(), 1);
}

#[test]
fn the_value_under_the_cursor_is_found() {
    assert_eq!(value_at("dinner from:lo", 14), Some((Key::From, 12..14)));
    assert_eq!(value_at("from:", 5), Some((Key::From, 5..5)));
    assert_eq!(value_at("-in:\"Family ch", 14), Some((Key::In, 4..14)));
    assert_eq!(value_at("from:lo dinner", 10), None);
    assert_eq!(value_at("(from:lo)", 9), None);
    assert_eq!(value_at("\"from:lo\"", 8), None);
    assert_eq!(value_at("dinner", 3), None);
}

#[test]
fn an_excerpt_marks_every_word() {
    let shown = excerpt("Dinner at the Café,\nor dinner at home", &["dinner", "cafe"]);
    assert_eq!(shown.text, "Dinner at the Café, or dinner at home");
    let marked: Vec<&str> = shown.marks.iter().map(|range| &shown.text[range.clone()]).collect();
    assert_eq!(marked, ["Dinner", "Café", "dinner"]);
    let long = excerpt(&format!("{}needle", "é ".repeat(60)), &["needle"]);
    assert!(long.text.starts_with('…'));
    assert_eq!(&long.text[long.marks[0].clone()], "needle");
}

#[test]
fn a_search_is_described_in_words() {
    assert_eq!(
        parse("in:Family from:Lotte has:photo after:2026-01-01")
            .expect("parses")
            .describe(),
        "Messages in Family, from Lotte, with a photo, after 1 January 2026"
    );
    assert_eq!(
        parse("from:me has:link during:last-week")
            .expect("parses")
            .describe(),
        "Messages from you, with a link, last week"
    );
    assert_eq!(
        parse("dinner -friday sort:oldest")
            .expect("parses")
            .describe(),
        "Messages with \"dinner\", without \"friday\", oldest first"
    );
    assert_eq!(
        parse("dinner (friday OR saturday)")
            .expect("parses")
            .describe(),
        "Messages with \"dinner\", either with \"friday\" or with \"saturday\""
    );
    assert_eq!(
        parse("at:22:00-06:00 longer:90")
            .expect("parses")
            .describe(),
        "Messages between 22:00 and 06:00, longer than 1 minute and 30 seconds"
    );
    assert_eq!(parse("").expect("parses").describe(), "");
}

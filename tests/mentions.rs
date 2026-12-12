use kwebbol::mentions::{
    decode_mentions, encode_mentions, mention_query, mention_ranges, search_members, show_names,
    user_of, wire_text,
};
use kwebbol::model::{Member, Mention};

fn member(name: &str, jid: &str) -> Member {
    Member {
        jid: jid.to_string().into(),
        name: name.to_string().into(),
    }
}

fn mention(name: &str, me: bool) -> Mention {
    Mention {
        name: name.to_string().into(),
        me,
    }
}

#[test]
fn an_at_sign_starts_a_query_at_the_start_of_a_word() {
    assert_eq!(mention_query("@", 1), Some((0..1, "")));
    assert_eq!(mention_query("Hi @an", 6), Some((3..6, "an")));
    assert_eq!(mention_query("Hi @an there", 12), None);
    assert_eq!(mention_query("mail me@example.com", 19), None);
    assert_eq!(mention_query("no at sign", 5), None);
}

#[test]
fn members_that_start_with_the_query_come_first() {
    let members = [
        member("Bram", "1@s.whatsapp.net"),
        member("Joanna", "2@s.whatsapp.net"),
        member("Anna de Vries", "3@s.whatsapp.net"),
        member("Piet Anders", "4@s.whatsapp.net"),
    ];
    let names: Vec<_> = search_members(&members, "an", 8)
        .iter()
        .map(|m| m.name.to_string())
        .collect();
    assert_eq!(names, ["Anna de Vries", "Piet Anders", "Joanna"]);
    assert_eq!(search_members(&members, "", 2).len(), 2);
}

#[test]
fn picked_names_become_numbers_on_the_wire() {
    let picked = [
        member("Ann", "31611111111@s.whatsapp.net"),
        member("Ann Smit", "31622222222@s.whatsapp.net"),
        member("Gone", "31633333333@s.whatsapp.net"),
    ];
    let (text, jids) = wire_text("@Ann Smit and @Ann, hi", &picked);
    assert_eq!(text, "@31622222222 and @31611111111, hi");
    assert_eq!(
        jids,
        ["31622222222@s.whatsapp.net", "31611111111@s.whatsapp.net"]
    );
    let (text, jids) = wire_text("mail@Ann.com", &picked);
    assert_eq!(text, "mail@Ann.com");
    assert!(jids.is_empty());
}

#[test]
fn received_numbers_become_names() {
    let people = [
        ("31611111111".to_string(), "Ann".to_string()),
        ("1234".to_string(), "You".to_string()),
    ];
    assert_eq!(
        show_names("@31611111111 and @1234!", &people),
        "@Ann and @You!"
    );
    assert_eq!(show_names("@316111111112", &people), "@316111111112");
    assert_eq!(user_of("31611111111@s.whatsapp.net"), "31611111111");
    assert_eq!(user_of("98765@lid"), "98765");
}

#[test]
fn mentions_are_found_in_the_text() {
    let mentions = [
        mention("Ann", false),
        mention("You", true),
        mention("Ann Smit", false),
    ];
    let text = "@Ann Smit, @Ann and @You";
    let ranges = mention_ranges(text, &mentions);
    let found: Vec<_> = ranges
        .iter()
        .map(|(range, me)| (&text[range.clone()], *me))
        .collect();
    assert_eq!(
        found,
        [("@Ann Smit", false), ("@Ann", false), ("@You", true)]
    );
}

#[test]
fn mentions_survive_storage() {
    let mentions = vec![mention("Ann", false), mention("You", true)];
    assert_eq!(decode_mentions(&encode_mentions(&mentions)), mentions);
    assert!(decode_mentions("").is_empty());
}

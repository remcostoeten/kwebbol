use kwebbol::smileys::{Draft, Replacement};

fn type_out(text: &str) -> Draft {
    let mut draft = Draft::default();
    for (ix, c) in text.char_indices() {
        let end = ix + c.len_utf8();
        assert_eq!(draft.update(&text[..end], end), Some(c));
    }
    draft
}

#[test]
fn every_smiley_becomes_an_emoji() {
    let pairs = [
        (":) :-)", "🙂 🙂"),
        (":( :-(", "🙁 🙁"),
        (":d :-d :D :-D", "😃 😃 😃 😃"),
        (":p :-p :P :-P", "😛 😛 😛 😛"),
        (";) ;-)", "😉 😉"),
        (":o :-o :O :-O", "😮 😮 😮 😮"),
        (":'(", "😢"),
        ("<3", "❤️"),
    ];
    for (typed, sent) in pairs {
        assert_eq!(type_out(typed).convert(), sent);
    }
}

#[test]
fn smileys_inside_other_text_stay_unchanged() {
    for text in ["https://example.com", "10:30", "foo:d", ":)x", "(:p)", ":", ""] {
        assert_eq!(type_out(text).convert(), text);
    }
}

#[test]
fn whitespace_after_a_smiley_converts_it() {
    let found = type_out("hi :-) ").smiley_before(7);
    assert_eq!(found, Some(Replacement { range: 3..6, glyph: "🙂" }));
    let found = type_out("<3\n").smiley_before(3);
    assert_eq!(found, Some(Replacement { range: 0..2, glyph: "❤️" }));
    assert_eq!(type_out("foo:d ").smiley_before(6), None);
}

#[test]
fn space_typed_before_existing_text_converts_the_smiley() {
    let mut draft = type_out(":) foo");
    assert_eq!(draft.update(":)  foo", 3), Some(' '));
    assert_eq!(draft.smiley_before(3), Some(Replacement { range: 0..2, glyph: "🙂" }));
}

#[test]
fn undone_smiley_stays_as_text_when_sent() {
    let mut draft = type_out(":) ");
    draft.update("🙂 ", 5);
    assert_eq!(draft.update(":) ", 3), None);
    assert_eq!(draft.smiley_before(3), None);
    assert_eq!(draft.update(":) :", 4), Some(':'));
    assert_eq!(draft.update(":) :)", 5), Some(')'));
    assert_eq!(draft.convert(), ":) 🙂");
}

#[test]
fn pasted_text_keeps_its_smileys_when_text_around_it_changes() {
    let mut draft = type_out("a ");
    assert_eq!(draft.update("a x :) y", 8), None);
    assert_eq!(draft.update("ab x :) y", 2), Some('b'));
    assert_eq!(draft.update("ab x :) y ", 10), Some(' '));
    assert_eq!(draft.update("ab x :) y :", 11), Some(':'));
    assert_eq!(draft.update("ab x :) y :p", 12), Some('p'));
    assert_eq!(draft.convert(), "ab x :) y 😛");
}

#[test]
fn text_of_a_message_being_edited_is_kept() {
    let mut draft = Draft::literal("hi :)");
    assert_eq!(draft.convert(), "hi :)");
    draft.update("", 0);
    draft.update(":", 1);
    draft.update(":)", 2);
    assert_eq!(draft.convert(), "🙂");
}

#[test]
fn closing_colon_inserts_a_full_name() {
    let found = type_out("zo :smirk:").name_before(10);
    assert_eq!(found, Some(Replacement { range: 3..10, glyph: "😏" }));
    assert_eq!(type_out(":smir:").name_before(6), None);
    assert_eq!(type_out("x:smirk:").name_before(8), None);
    assert_eq!(type_out("::").name_before(2), None);
}

#[test]
fn name_is_looked_up_from_two_letters() {
    let token = type_out("hi :laug").token(8).expect("a name is being typed");
    assert_eq!((token.range, token.query.as_str()), (3..8, "laug"));
    assert_eq!(type_out("hi :laug").token(3), None);
    for text in [":l", "10:30", "x:laug", ":30pm", ":laug,", "laug", ":laug "] {
        assert_eq!(type_out(text).token(text.len()), None, "{text}");
    }
}

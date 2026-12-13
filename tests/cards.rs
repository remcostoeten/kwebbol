use kwebbol::cards::{PollProblem, card_message, new_poll, vcard};
use kwebbol::model::Media;

const SECRET: [u8; 32] = [7; 32];

fn options(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn empty_options_are_left_out_of_a_poll() {
    let poll = new_poll(" Dinner? ", &options(&["Pizza", " ", "Soup ", ""]), true).expect("a valid poll");
    assert_eq!(poll.question, "Dinner?");
    assert!(poll.multiple);
    let names: Vec<String> = poll.options.iter().map(|option| option.name.to_string()).collect();
    assert_eq!(names, ["Pizza", "Soup"]);
    assert!(poll.options.iter().all(|option| option.votes == 0 && !option.mine));
}

#[test]
fn a_poll_needs_a_question_and_two_to_twelve_different_options() {
    let problem = |question: &str, names: &[&str]| new_poll(question, &options(names), false).err();
    assert_eq!(problem("", &["a", "b"]), Some(PollProblem::NoQuestion));
    assert_eq!(problem("q", &["a", ""]), Some(PollProblem::FewOptions));
    assert_eq!(problem("q", &["a", "b", "a "]), Some(PollProblem::Duplicate("a".into())));
    assert_eq!(problem(&"q".repeat(256), &["a", "b"]), Some(PollProblem::LongQuestion));
    assert_eq!(problem("q", &["a", &"b".repeat(101)]), Some(PollProblem::LongOption));
    let many: Vec<String> = (0..13).map(|ix| ix.to_string()).collect();
    assert_eq!(new_poll("q", &many, false).err(), Some(PollProblem::ManyOptions));
    assert!(new_poll("q", &many[..12], false).is_ok());
}

#[test]
fn a_poll_message_carries_the_secret_and_the_number_of_answers() {
    let single = new_poll("q", &options(&["a", "b"]), false).expect("a valid poll");
    let message = card_message(&Media::Poll(single), &SECRET).expect("a message");
    let created = message.poll_creation_message_v3.as_option().expect("a poll with one answer");
    assert_eq!(created.selectable_options_count, Some(1));
    assert_eq!(created.options[1].option_name.as_deref(), Some("b"));
    let context = message.message_context_info.as_option().expect("a context");
    assert_eq!(context.message_secret.as_deref(), Some(&SECRET[..]));

    let several = new_poll("q", &options(&["a", "b"]), true).expect("a valid poll");
    let message = card_message(&Media::Poll(several), &SECRET).expect("a message");
    let created = message.poll_creation_message.as_option().expect("a poll with several answers");
    assert_eq!(created.selectable_options_count, Some(0));
}

#[test]
fn a_contact_card_is_escaped_and_has_the_whatsapp_number() {
    assert_eq!(
        vcard("Bakker, Lotte; \\work\nTEL:1", "+31612345678"),
        "BEGIN:VCARD\nVERSION:3.0\nN:;Bakker\\, Lotte\\; \\\\work\\nTEL:1;;;\nFN:Bakker\\, Lotte\\; \\\\work\\nTEL:1\n\
         TEL;type=CELL;type=VOICE;waid=31612345678:+31612345678\nEND:VCARD"
    );
}

#[test]
fn contacts_and_locations_become_messages_and_photos_do_not() {
    let contact = Media::Contact {
        name: "Lotte".into(),
        number: "+31612345678".into(),
    };
    let message = card_message(&contact, &SECRET).expect("a message");
    assert_eq!(message.contact_message.as_option().and_then(|contact| contact.display_name.as_deref()), Some("Lotte"));
    let message = card_message(&Media::Location { lat: 52.37, lng: 4.89 }, &SECRET).expect("a message");
    let location = message.location_message.as_option().expect("a location");
    assert_eq!((location.degrees_latitude, location.degrees_longitude), (Some(52.37), Some(4.89)));
    assert!(card_message(&Media::Photo, &SECRET).is_none());
}

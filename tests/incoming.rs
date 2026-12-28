use kwebbol::incoming::{Content, Parsed, parse, size_label};
use kwebbol::model::Media;
use whatsapp_rust::prelude::*;

fn content(message: &wa::Message) -> Content {
    match parse(message) {
        Parsed::Content(content) => content,
        _ => panic!("expected something to show"),
    }
}

fn key(id: &str) -> MessageField<wa::MessageKey> {
    let mut key = wa::MessageKey::default();
    key.id = Some(id.to_string());
    MessageField::some(key)
}

fn text_with_quote() -> wa::Message {
    let mut context = wa::ContextInfo::default();
    context.stanza_id = Some("first".to_string());
    context.quoted_message = MessageField::some(wa::Message::text("when?".to_string()));
    let mut extended = wa::message::ExtendedTextMessage::default();
    extended.text = Some("see https://www.example.com/menu".to_string());
    extended.matched_text = Some("https://www.example.com/menu".to_string());
    extended.title = Some("Menu".to_string());
    extended.context_info = MessageField::some(context);
    let mut message = wa::Message::default();
    message.extended_text_message = MessageField::some(extended);
    message
}

#[test]
fn text_keeps_its_link_and_quote() {
    assert_eq!(content(&wa::Message::text("hoi".to_string())).text, "hoi");
    let shown = content(&text_with_quote());
    assert_eq!(shown.text, "see https://www.example.com/menu");
    assert_eq!(shown.link.expect("link is read").domain.to_string(), "example.com");
    let (target, _, quoted) = shown.quote.expect("quote is read");
    assert_eq!(target.as_deref(), Some("first"));
    assert_eq!(quoted, "when?");
}

#[test]
fn photos_and_videos_keep_their_caption_and_size() {
    let mut image = wa::message::ImageMessage::default();
    image.caption = Some("the view".to_string());
    image.width = Some(640);
    image.height = Some(480);
    image.direct_path = Some("/path".to_string());
    image.media_key = Some(vec![1; 32]);
    image.file_sha256 = Some(vec![2; 32]);
    let mut message = wa::Message::default();
    message.image_message = MessageField::some(image);
    let shown = content(&message);
    assert!(matches!(shown.media, Media::Photo));
    assert_eq!((shown.text.as_str(), shown.width, shown.height), ("the view", 640, 480));
    assert_eq!(shown.keys.expect("keys are read").kind, "image");

    let mut video = wa::message::VideoMessage::default();
    video.seconds = Some(12);
    video.gif_playback = Some(true);
    let mut message = wa::Message::default();
    message.video_message = MessageField::some(video);
    assert!(matches!(
        content(&message).media,
        Media::Video { seconds: 12, gif: true }
    ));
}

#[test]
fn voice_notes_audio_files_and_documents_differ() {
    let mut audio = wa::message::AudioMessage::default();
    audio.seconds = Some(5);
    audio.ptt = Some(true);
    let mut message = wa::Message::default();
    message.audio_message = MessageField::some(audio.clone());
    assert!(matches!(content(&message).media, Media::Voice(note) if note.seconds == 5));

    audio.ptt = Some(false);
    audio.mimetype = Some("audio/mpeg".to_string());
    message.audio_message = MessageField::some(audio);
    assert!(matches!(content(&message).media, Media::File(file) if file.name.to_string() == "Audio.mp3"));

    let mut document = wa::message::DocumentMessage::default();
    document.file_name = Some("scan.pdf".to_string());
    document.file_length = Some(3 * 1_048_576);
    let mut message = wa::Message::default();
    message.document_message = MessageField::some(document);
    let Media::File(file) = content(&message).media else {
        panic!("expected a file");
    };
    assert_eq!(
        (file.name.to_string().as_str(), file.meta.to_string().as_str()),
        ("scan.pdf", "3.0 MB")
    );
}

#[test]
fn places_stickers_and_contacts_are_read() {
    let mut location = wa::message::LocationMessage::default();
    location.degrees_latitude = Some(52.0);
    location.degrees_longitude = Some(5.0);
    let mut message = wa::Message::default();
    message.location_message = MessageField::some(location.clone());
    assert!(matches!(content(&message).media, Media::Location { lat, lng } if lat == 52.0 && lng == 5.0));

    location.is_live = Some(true);
    message.location_message = MessageField::some(location);
    assert!(matches!(content(&message).media, Media::LiveLocation(_)));

    let mut message = wa::Message::default();
    message.live_location_message = MessageField::some(wa::message::LiveLocationMessage::default());
    assert!(matches!(content(&message).media, Media::LiveLocation(_)));

    let mut message = wa::Message::default();
    message.sticker_message = MessageField::some(wa::message::StickerMessage::default());
    assert!(matches!(content(&message).media, Media::Sticker));

    let mut contact = wa::message::ContactMessage::default();
    contact.display_name = Some("Lotte".to_string());
    let mut message = wa::Message::default();
    message.contact_message = MessageField::some(contact);
    assert!(matches!(content(&message).media, Media::Contact { name, .. } if name.to_string() == "Lotte"));
}

#[test]
fn a_poll_keeps_its_question_options_and_secret() {
    let options = ["Pizza", "Soup"].map(|name| {
        let mut option = wa::message::poll_creation_message::Option::default();
        option.option_name = Some(name.to_string());
        option
    });
    let mut poll = wa::message::PollCreationMessage::default();
    poll.name = Some("Dinner?".to_string());
    poll.options = options.into_iter().collect();
    poll.selectable_options_count = Some(0);
    let mut context = wa::MessageContextInfo::default();
    context.message_secret = Some(vec![3; 32]);
    let mut message = wa::Message::default();
    message.poll_creation_message_v3 = MessageField::some(poll);
    message.message_context_info = MessageField::some(context);
    let draft = content(&message).poll.expect("poll is read");
    assert_eq!(draft.question, "Dinner?");
    assert_eq!(draft.options, ["Pizza", "Soup"]);
    assert_eq!(draft.selectable, 0);
    assert_eq!(draft.secret, Some(vec![3; 32]));
}

#[test]
fn reactions_and_changes_point_at_the_earlier_message() {
    let mut reaction = wa::message::ReactionMessage::default();
    reaction.key = key("first");
    reaction.text = Some("👍".to_string());
    let mut message = wa::Message::default();
    message.reaction_message = MessageField::some(reaction);
    assert!(matches!(parse(&message), Parsed::Reaction { target, emoji } if target == "first" && emoji == "👍"));

    let mut protocol = wa::message::ProtocolMessage::default();
    protocol.key = key("first");
    protocol.r#type = Some(wa::message::protocol_message::Type::REVOKE);
    let mut message = wa::Message::default();
    message.protocol_message = MessageField::some(protocol.clone());
    assert!(matches!(parse(&message), Parsed::Revoke { target } if target == "first"));

    protocol.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
    protocol.edited_message = MessageField::some(wa::Message::text("lunch".to_string()));
    message.protocol_message = MessageField::some(protocol);
    assert!(matches!(parse(&message), Parsed::Edit { target, text } if target == "first" && text == "lunch"));
}

#[test]
fn a_timer_change_and_keys_are_not_shown() {
    let mut protocol = wa::message::ProtocolMessage::default();
    protocol.r#type = Some(wa::message::protocol_message::Type::EPHEMERAL_SETTING);
    protocol.ephemeral_expiration = Some(86_400);
    let mut message = wa::Message::default();
    message.protocol_message = MessageField::some(protocol);
    assert!(matches!(parse(&message), Parsed::Timer { seconds: 86_400 }));

    assert!(matches!(parse(&wa::Message::default()), Parsed::Skip));
}

#[test]
fn a_file_size_is_shown_in_whole_kilobytes_or_megabytes() {
    assert_eq!(size_label(None), "");
    assert_eq!(size_label(Some(10)), "1 KB");
    assert_eq!(size_label(Some(2048)), "2 KB");
    assert_eq!(size_label(Some(1_572_864)), "1.5 MB");
}

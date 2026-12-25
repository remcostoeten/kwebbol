use kwebbol::placeholder::needs_placeholder;
use whatsapp_rust::prelude::*;

fn context() -> MessageField<wa::MessageContextInfo> {
    let mut context = wa::MessageContextInfo::default();
    context.message_secret = Some(vec![1; 32]);
    MessageField::some(context)
}

#[test]
fn a_kind_without_a_view_gets_a_line() {
    let mut template = wa::message::TemplateMessage::default();
    template.template_id = Some("template".to_string());
    let mut message = wa::Message::default();
    message.template_message = MessageField::some(template);
    assert!(needs_placeholder(&message));
}

#[test]
fn a_kind_newer_than_this_version_gets_a_line() {
    let mut message = wa::Message::default();
    message.message_context_info = context();
    assert!(needs_placeholder(&message));
}

#[test]
fn keys_and_album_headers_get_no_line() {
    assert!(!needs_placeholder(&wa::Message::default()));

    let mut key = wa::message::SenderKeyDistributionMessage::default();
    key.group_id = Some("group@g.us".to_string());
    let mut message = wa::Message::default();
    message.sender_key_distribution_message = MessageField::some(key);
    message.message_context_info = context();
    assert!(!needs_placeholder(&message));

    let mut album = wa::message::AlbumMessage::default();
    album.expected_image_count = Some(3);
    let mut inner = wa::Message::default();
    inner.album_message = MessageField::some(album);
    let mut wrapper = wa::message::FutureProofMessage::default();
    wrapper.message = MessageField::some(inner);
    let mut disappearing = wa::Message::default();
    disappearing.ephemeral_message = MessageField::some(wrapper);
    assert!(!needs_placeholder(&disappearing));
}

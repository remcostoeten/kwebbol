use whatsapp_rust::prelude::*;

/**
 * @name needs_placeholder
 * @description Whether a message with nothing Kwebbol can show still gets a line in the chat. Keys, votes, pins and other messages that only belong to another one get none.
 *
 * @example
 * if needs_placeholder(&message) { media = Media::Unsupported; }
 */
pub fn needs_placeholder(message: &wa::Message) -> bool {
    let base = message.get_base_message();
    let without_a_line = [
        message.sender_key_distribution_message.is_set(),
        message.fast_ratchet_key_sender_key_distribution_message.is_set(),
        base.sender_key_distribution_message.is_set(),
        base.protocol_message.is_set(),
        base.reaction_message.is_set(),
        base.enc_reaction_message.is_set(),
        base.comment_message.is_set(),
        base.enc_comment_message.is_set(),
        base.poll_update_message.is_set(),
        base.poll_add_option_message.is_set(),
        base.enc_event_response_message.is_set(),
        base.secret_encrypted_message.is_set(),
        base.conditional_reveal_message.is_set(),
        base.keep_in_chat_message.is_set(),
        base.pin_in_chat_message.is_set(),
        base.album_message.is_set(),
        base.call.is_set(),
        base.scheduled_call_edit_message.is_set(),
        base.cancel_payment_request_message.is_set(),
        base.decline_payment_request_message.is_set(),
        base.split_payment_update_message.is_set(),
        base.sticker_sync_rmr_message.is_set(),
        base.status_notification_message.is_set(),
        base.status_sticker_interaction_message.is_set(),
        base.message_history_bundle.is_set(),
        base.message_history_notice.is_set(),
        base.group_root_key_share.is_set(),
        base.root_secret_distribute_message.is_set(),
    ];
    // A kind newer than this version decodes as a message with only its context.
    *message != wa::Message::default() && !without_a_line.contains(&true)
}

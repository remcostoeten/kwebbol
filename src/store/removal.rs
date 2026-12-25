use gpui_kit::Context;

use super::Store;
use crate::model::MessageId;
use crate::wa::{Command, Removal};

impl Store {
    /**
     * @name delete_for_me
     * @description Deletes a message in the open chat for you only, here and on your phone.
     *
     * @example
     * store.delete_for_me(message.id, cx);
     */
    pub fn delete_for_me(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some((chat, wire_id)) = self.current().and_then(|chat| {
            let found = chat.messages.iter().find(|m| m.id == message)?;
            Some((chat.id.clone(), found.wire_id.clone()?))
        }) else {
            return;
        };
        self.forget_pin(&chat, &wire_id);
        self.forget_removed(&chat, &[wire_id.to_string()], false);
        self.bridge.send(Command::Remove(Removal::DeleteMessage {
            chat: chat.to_string(),
            wire_id: wire_id.to_string(),
        }));
        self.changed(cx);
    }

    /**
     * @name clear_chat
     * @description Removes the messages of the open chat, here and on your phone. Starred messages stay.
     *
     * @example
     * store.clear_chat(cx);
     */
    pub fn clear_chat(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.current() else {
            return;
        };
        let id = chat.id.clone();
        let wire_ids: Vec<String> = chat
            .messages
            .iter()
            .chain(chat.preview.as_ref())
            .filter(|message| !message.starred)
            .filter_map(|message| message.wire_id.as_ref().map(ToString::to_string))
            .collect();
        for wire_id in &wire_ids {
            self.forget_pin(&id, wire_id);
        }
        self.forget_removed(&id, &wire_ids, false);
        if let Some(chat) = self.chat_mut(&id) {
            chat.unread = 0;
        }
        self.bridge.send(Command::Remove(Removal::ClearChat {
            chat: id.to_string(),
        }));
        self.changed(cx);
    }

    /**
     * @name delete_chat
     * @description Removes the open chat and its messages, here and on your phone.
     *
     * @example
     * store.delete_chat(cx);
     */
    pub fn delete_chat(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        self.forget_removed(&id, &[], true);
        self.bridge.send(Command::Remove(Removal::DeleteChat {
            chat: id.to_string(),
        }));
        self.changed(cx);
    }

    pub(super) fn restore_removed(&mut self, chat: &str, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat_mut(chat) {
            chat.loaded = false;
        }
        self.schedule_reload(false, cx);
    }
}

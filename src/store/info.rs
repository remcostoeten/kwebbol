use std::collections::HashMap;

use gpui_kit::Context;

use super::Store;
use crate::model::{ChatId, GroupDetails};
use crate::wa::{Command, InfoAnswer, InfoRequest};

#[derive(Default)]
pub struct GroupInfo {
    pub details: Option<GroupDetails>,
    pub failed: bool,
    pub left: bool,
}

#[derive(Default)]
pub(super) struct InfoState {
    groups: HashMap<ChatId, GroupInfo>,
}

impl InfoState {
    pub(super) fn forget(&mut self, chat: &str) {
        self.groups.remove(chat);
    }
}

impl Store {
    /**
     * @name load_group_info
     * @description Asks WhatsApp for the description, members and invite link of a group. What is already known stays in view.
     *
     * @example
     * store.load_group_info(&chat, cx);
     */
    pub fn load_group_info(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        self.info.groups.entry(chat.clone()).or_default().failed = false;
        self.ask_info(InfoRequest::Group {
            chat: chat.to_string(),
        });
        cx.notify();
    }

    /**
     * @name group_info
     * @description What is known about a group, once its info has been asked for.
     *
     * @example
     * let members = store.group_info(&chat).and_then(|info| info.details.as_ref());
     */
    pub fn group_info(&self, chat: &str) -> Option<&GroupInfo> {
        self.info.groups.get(chat)
    }

    /**
     * @name leave_group
     * @description Leaves a group. It shows as left at once, and returns when WhatsApp refuses.
     *
     * @example
     * store.leave_group(&chat, cx);
     */
    pub fn leave_group(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        self.info.groups.entry(chat.clone()).or_default().left = true;
        self.ask_info(InfoRequest::Leave {
            chat: chat.to_string(),
        });
        cx.notify();
    }

    pub(super) fn follow_members(&mut self, chat: &str) {
        if self.info.groups.contains_key(chat) {
            self.ask_info(InfoRequest::Group {
                chat: chat.to_string(),
            });
        }
    }

    pub(super) fn apply_info(&mut self, answer: InfoAnswer) {
        match answer {
            InfoAnswer::Group { chat, details } => {
                let info = self.info.groups.entry(chat.into()).or_default();
                match details {
                    Some(details) => {
                        info.left = !details.includes_me();
                        info.failed = false;
                        info.details = Some(details);
                    }
                    None => info.failed = true,
                }
            }
            InfoAnswer::Left { chat, left } => {
                self.info.groups.entry(chat.into()).or_default().left = left;
            }
        }
    }

    fn ask_info(&self, request: InfoRequest) {
        self.bridge.send(Command::Info(request));
    }
}

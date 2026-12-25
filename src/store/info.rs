use std::collections::HashMap;

use gpui_kit::{Context, SharedString};

use super::Store;
use crate::model::{ChatId, CommonGroup, GroupDetails, GroupInvite};
use crate::wa::{Command, InfoAnswer, InfoRequest, Membership};

#[derive(Default)]
pub struct GroupInfo {
    pub details: Option<GroupDetails>,
    pub failed: bool,
    pub left: bool,
}

#[derive(Default)]
pub struct ContactInfo {
    pub about: Option<SharedString>,
    pub groups: Option<Vec<CommonGroup>>,
    pub about_failed: bool,
    pub groups_failed: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InviteStep {
    Looking,
    Ready,
    Joining,
    Requested,
    Joined(SharedString),
    Failed(&'static str),
}

pub struct Invite {
    code: String,
    pub group: Option<GroupInvite>,
    pub step: InviteStep,
}

#[derive(Default)]
pub(super) struct InfoState {
    groups: HashMap<ChatId, GroupInfo>,
    contacts: HashMap<ChatId, ContactInfo>,
    invite: Option<Invite>,
}

impl InfoState {
    pub(super) fn forget(&mut self, chat: &str) {
        self.groups.remove(chat);
        self.contacts.remove(chat);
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

    /**
     * @name load_contact_info
     * @description Asks WhatsApp for the about text of a person and the groups you share. What is already known stays in view.
     *
     * @example
     * store.load_contact_info(&chat, cx);
     */
    pub fn load_contact_info(&mut self, chat: &ChatId, cx: &mut Context<Self>) {
        let info = self.info.contacts.entry(chat.clone()).or_default();
        info.about_failed = false;
        info.groups_failed = false;
        self.ask_info(InfoRequest::Contact {
            chat: chat.to_string(),
        });
        cx.notify();
    }

    /**
     * @name contact_info
     * @description What is known about a person, once their info has been asked for.
     *
     * @example
     * let about = store.contact_info(&chat).and_then(|info| info.about.clone());
     */
    pub fn contact_info(&self, chat: &str) -> Option<&ContactInfo> {
        self.info.contacts.get(chat)
    }

    /**
     * @name look_up_invite
     * @description Asks WhatsApp which group an invite link leads to, without joining it.
     *
     * @example
     * store.look_up_invite("AbC123".to_string(), cx);
     */
    pub fn look_up_invite(&mut self, code: String, cx: &mut Context<Self>) {
        self.info.invite = Some(Invite {
            code: code.clone(),
            group: None,
            step: InviteStep::Looking,
        });
        self.ask_info(InfoRequest::Invite { code });
        cx.notify();
    }

    /**
     * @name invite
     * @description The group invite that was last looked up, and how far joining it is.
     *
     * @example
     * let ready = store.invite().is_some_and(|invite| invite.step == InviteStep::Ready);
     */
    pub fn invite(&self) -> Option<&Invite> {
        self.info.invite.as_ref()
    }

    /**
     * @name join_group
     * @description Joins the group of the invite that was looked up. Does nothing while it is joining or already asked for.
     *
     * @example
     * store.join_group(cx);
     */
    pub fn join_group(&mut self, cx: &mut Context<Self>) {
        let Some(invite) = self.info.invite.as_mut().filter(|invite| {
            invite.group.is_some()
                && matches!(invite.step, InviteStep::Ready | InviteStep::Failed(_))
        }) else {
            return;
        };
        invite.step = InviteStep::Joining;
        let code = invite.code.clone();
        self.ask_info(InfoRequest::Join { code });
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
            InfoAnswer::About { chat, about } => {
                let info = self.info.contacts.entry(chat.into()).or_default();
                match about {
                    Some(about) => {
                        info.about = Some(about.into());
                        info.about_failed = false;
                    }
                    None => info.about_failed = true,
                }
            }
            InfoAnswer::CommonGroups { chat, groups } => {
                let info = self.info.contacts.entry(chat.into()).or_default();
                match groups {
                    Some(groups) => info.groups = Some(groups),
                    None => info.groups_failed = true,
                }
            }
            InfoAnswer::Invite { code, group } => {
                if let Some(invite) = self.invite_for(&code) {
                    invite.step = match &group {
                        Some(_) => InviteStep::Ready,
                        None => InviteStep::Failed(
                            "This link did not open. It may be reset, or you are offline.",
                        ),
                    };
                    invite.group = group;
                }
            }
            InfoAnswer::Joined { code, membership } => {
                if let Some(invite) = self.invite_for(&code) {
                    invite.step = match membership {
                        Some(Membership::Joined(jid)) => InviteStep::Joined(jid.into()),
                        Some(Membership::Requested) => InviteStep::Requested,
                        None => InviteStep::Failed(
                            "Could not join. You may be offline, or the group is full.",
                        ),
                    };
                }
            }
        }
    }

    fn invite_for(&mut self, code: &str) -> Option<&mut Invite> {
        self.info
            .invite
            .as_mut()
            .filter(|invite| invite.code == code)
    }

    fn ask_info(&self, request: InfoRequest) {
        self.bridge.send(Command::Info(request));
    }
}

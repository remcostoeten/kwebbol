use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

use gpui_kit::Context;

use super::Store;
use crate::model::ChatId;
use crate::mute::{MuteFor, is_muted, save_mute};
use crate::wa::{Command, MenuAnswer, MenuRequest};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Report {
    Sending,
    Sent,
}

#[derive(Default)]
pub(super) struct MenuState {
    blocked: HashSet<ChatId>,
    locked_timers: HashSet<ChatId>,
    reports: HashMap<ChatId, Report>,
}

impl Store {
    /**
     * @name mute
     * @description Mutes the open chat for a while, or turns its notifications back on.
     *
     * @example
     * store.mute(Some(MuteFor::Week), cx);
     */
    pub fn mute(&mut self, mute_for: Option<MuteFor>, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        let muted = mute_for.is_some();
        let until = mute_for.and_then(|mute_for| mute_for.ends(chrono::Local::now().timestamp()));
        if let Some(chat) = self.chat_mut(&id) {
            chat.muted = muted;
            chat.muted_until = until;
        }
        if let Some(db) = self.db.clone() {
            let id = id.to_string();
            self.write("Could not save this chat's settings", cx, move || {
                let db = db.lock().unwrap_or_else(PoisonError::into_inner);
                save_mute(&db, &id, muted, until).map_err(|error| error.to_string())
            });
        }
        self.bridge.send(Command::Mute {
            chat: id.to_string(),
            muted,
            until,
        });
        self.changed(cx);
    }

    pub(super) fn end_mutes(&mut self) -> bool {
        let now = chrono::Local::now().timestamp();
        let mut ended = false;
        for chat in self.chats.iter_mut().filter(|chat| chat.muted) {
            if !is_muted(true, chat.muted_until, now) {
                chat.muted = false;
                chat.muted_until = None;
                ended = true;
            }
        }
        ended
    }

    pub(super) fn refresh_mutes(&mut self, cx: &mut Context<Self>) {
        if self.end_mutes() {
            self.changed(cx);
        }
    }

    /**
     * @name check_timer
     * @description Asks WhatsApp whether you may change the disappearing message timer of the open group.
     *
     * @example
     * store.check_timer();
     */
    pub fn check_timer(&self) {
        if let Some(chat) = self.current().filter(|chat| chat.group) {
            self.ask(MenuRequest::CheckTimer {
                chat: chat.id.to_string(),
            });
        }
    }

    /**
     * @name timer_locked
     * @description Whether only admins may change the timer of the open group, and you are not one.
     *
     * @example
     * if store.timer_locked() { println!("Ask an admin"); }
     */
    pub fn timer_locked(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|id| self.menu.locked_timers.contains(id))
    }

    /**
     * @name set_timer
     * @description Changes after how many seconds new messages in the open chat disappear, where 0 keeps them. The old timer returns when WhatsApp refuses.
     *
     * @example
     * store.set_timer(604_800, cx);
     */
    pub fn set_timer(&mut self, seconds: u32, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&id).filter(|chat| chat.timer != seconds) else {
            return;
        };
        chat.timer = seconds;
        self.ask(MenuRequest::SetTimer {
            chat: id.to_string(),
            seconds,
        });
        self.changed(cx);
    }

    /**
     * @name blocked
     * @description Whether you blocked the person in the open chat.
     *
     * @example
     * if store.blocked() { println!("Blocked"); }
     */
    pub fn blocked(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|id| self.menu.blocked.contains(id))
    }

    /**
     * @name set_blocked
     * @description Blocks or unblocks the person in the open chat. Does nothing in groups.
     *
     * @example
     * store.set_blocked(true, cx);
     */
    pub fn set_blocked(&mut self, blocked: bool, cx: &mut Context<Self>) {
        let Some(id) = self
            .current()
            .filter(|chat| !chat.group)
            .map(|chat| chat.id.clone())
        else {
            return;
        };
        self.ask(MenuRequest::Block {
            chat: id.to_string(),
            blocked,
        });
        self.mark_blocked(id, blocked);
        self.changed(cx);
    }

    /**
     * @name report_person
     * @description Reports the person in the open chat to WhatsApp, and blocks them too when asked. Does nothing in groups.
     *
     * @example
     * store.report_person(true, cx);
     */
    pub fn report_person(&mut self, block: bool, cx: &mut Context<Self>) {
        let Some(id) = self
            .current()
            .filter(|chat| !chat.group)
            .map(|chat| chat.id.clone())
        else {
            return;
        };
        self.ask(MenuRequest::Report {
            chat: id.to_string(),
            block,
        });
        self.menu.reports.insert(id, Report::Sending);
        self.changed(cx);
    }

    /**
     * @name person_report
     * @description How far the report about the person in the open chat is, if there is one.
     *
     * @example
     * let sent = store.person_report() == Some(Report::Sent);
     */
    pub fn person_report(&self) -> Option<Report> {
        self.current
            .as_ref()
            .and_then(|id| self.menu.reports.get(id))
            .copied()
    }

    /**
     * @name forget_report
     * @description Forgets a report that was sent, so that the person in the open chat can be reported again.
     *
     * @example
     * store.forget_report();
     */
    pub fn forget_report(&mut self) {
        if let Some(id) = &self.current
            && self.menu.reports.get(id) == Some(&Report::Sent)
        {
            self.menu.reports.remove(id);
        }
    }

    pub(super) fn refresh_people(&mut self) {
        self.menu
            .reports
            .retain(|_, report| *report == Report::Sent);
        self.ask(MenuRequest::FetchBlocked);
    }

    pub(super) fn apply_menu(&mut self, answer: MenuAnswer) {
        match answer {
            MenuAnswer::Timer { chat, seconds } => {
                if let Some(chat) = self.chat_mut(&chat) {
                    chat.timer = seconds;
                }
            }
            MenuAnswer::TimerLocked { chat, locked: true } => {
                self.menu.locked_timers.insert(chat.into());
            }
            MenuAnswer::TimerLocked {
                chat,
                locked: false,
            } => {
                self.menu.locked_timers.remove(chat.as_str());
            }
            MenuAnswer::BlockedPeople(people) => {
                self.menu.blocked = people.into_iter().map(ChatId::from).collect();
            }
            MenuAnswer::Blocked { chat, blocked } => self.mark_blocked(chat.into(), blocked),
            MenuAnswer::Reported { chat, sent: true } => {
                self.menu.reports.insert(chat.into(), Report::Sent);
            }
            MenuAnswer::Reported { chat, sent: false } => {
                self.menu.reports.remove(chat.as_str());
            }
        }
    }

    fn mark_blocked(&mut self, id: ChatId, blocked: bool) {
        if blocked {
            self.menu.blocked.insert(id);
        } else {
            self.menu.blocked.remove(&id);
        }
    }

    fn ask(&self, request: MenuRequest) {
        self.bridge.send(Command::ChatMenu(request));
    }
}

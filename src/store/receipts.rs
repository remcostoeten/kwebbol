use gpui_kit::Context;

use super::Store;
use crate::db;
use crate::model::{ChatId, MessageId};
use crate::receipts::{self, Recipient};
use crate::wa::Command;

pub struct ReceiptList {
    pub chat: ChatId,
    pub wire_id: String,
    pub people: Vec<Recipient>,
    pub asking: bool,
    pub failed: bool,
    pub revision: u64,
}

#[derive(Default)]
pub(super) struct ReceiptState {
    list: Option<ReceiptList>,
    turn: u64,
}

impl Store {
    /**
     * @name load_recipients
     * @description Looks up who received and read one of your messages in the open chat, and keeps that up to date.
     *
     * @example
     * store.load_recipients(message, cx);
     */
    pub fn load_recipients(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some(chat) = self.current.clone() else {
            return;
        };
        let Some(wire_id) = self
            .current()
            .and_then(|chat| chat.messages.iter().find(|m| m.id == message))
            .and_then(|m| m.wire_id.as_ref())
            .map(ToString::to_string)
        else {
            return;
        };
        self.bridge.send(Command::Recipients {
            chat: chat.to_string(),
            wire_id: wire_id.clone(),
        });
        self.receipts.list = Some(ReceiptList {
            chat,
            wire_id,
            people: Vec::new(),
            asking: true,
            failed: false,
            revision: 0,
        });
        self.read_recipients(cx);
    }

    /**
     * @name recipients
     * @description Who received and read the message that was last looked up.
     *
     * @example
     * let people = store.recipients().map(|list| list.people.len());
     */
    pub fn recipients(&self) -> Option<&ReceiptList> {
        self.receipts.list.as_ref()
    }

    pub(super) fn follow_receipts(&mut self, chat: &str, ids: &[String], cx: &mut Context<Self>) {
        let followed = self
            .receipts
            .list
            .as_ref()
            .is_some_and(|list| list.chat.as_ref() == chat && ids.contains(&list.wire_id));
        if followed {
            self.read_recipients(cx);
        }
    }

    pub(super) fn apply_recipients(
        &mut self,
        chat: &str,
        wire_id: &str,
        failed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(list) = self
            .receipts
            .list
            .as_mut()
            .filter(|list| list.chat.as_ref() == chat && list.wire_id == wire_id)
        else {
            return;
        };
        list.asking = false;
        list.failed = failed;
        self.read_recipients(cx);
    }

    fn read_recipients(&mut self, cx: &mut Context<Self>) {
        self.receipts.turn = self.receipts.turn.wrapping_add(1);
        let turn = self.receipts.turn;
        let Some(list) = &self.receipts.list else {
            return;
        };
        let (chat, wire_id) = (list.chat.to_string(), list.wire_id.clone());
        let path = self.db_path.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(
                    async move { db::read(&path, |db| receipts::recipients(db, &chat, &wire_id)) },
                )
                .await;
            this.update(cx, |this, cx| {
                if this.receipts.turn != turn {
                    return;
                }
                let Some(list) = this.receipts.list.as_mut() else {
                    return;
                };
                match loaded {
                    Ok(people) => list.people = people,
                    Err(error) => log::error!("could not load who received a message: {error}"),
                }
                list.revision = turn;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

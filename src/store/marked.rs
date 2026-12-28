use gpui_kit::Context;

use super::Store;
use crate::db;
use crate::marked::{Pin, PinFor, load_pins};
use crate::model::MessageId;
use crate::wa::Command;

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

impl Store {
    /**
     * @name toggle_star
     * @description Stars a message in the open chat, or removes its star.
     *
     * @example
     * store.toggle_star(message.id, cx);
     */
    pub fn toggle_star(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        found.starred = !found.starred;
        let starred = found.starred;
        self.bridge.send(Command::Star {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            starred,
        });
        self.changed(cx);
    }

    /**
     * @name pin_message
     * @description Pins a message in the open chat for everyone, or unpins it when no length is given.
     *
     * @example
     * store.pin_message(message.id, Some(PinFor::Week), cx);
     */
    pub fn pin_message(
        &mut self,
        message: MessageId,
        pinned_for: Option<PinFor>,
        cx: &mut Context<Self>,
    ) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(found) = self
            .chat(&chat_id)
            .and_then(|chat| chat.messages.iter().find(|m| m.id == message))
        else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        let pin = pinned_for.and_then(|length| Pin::of(found, now() + i64::from(length.seconds())));
        self.forget_pin(&chat_id, &wire_id);
        if let Some(pin) = pin {
            self.pins.entry(chat_id.clone()).or_default().insert(0, pin);
        }
        self.bridge.send(Command::PinMessage {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            pinned_for,
        });
        self.changed(cx);
    }

    fn active_pins(&self) -> impl Iterator<Item = &Pin> {
        let now = now();
        self.current
            .as_ref()
            .and_then(|id| self.pins.get(id))
            .into_iter()
            .flatten()
            .filter(move |pin| pin.ends > now)
    }

    /**
     * @name pin
     * @description The last pinned message of the open chat whose time has not ended.
     *
     * @example
     * if let Some(pin) = store.pin() { println!("{}", pin.text); }
     */
    pub fn pin(&self) -> Option<&Pin> {
        self.active_pins().next()
    }

    /**
     * @name is_pinned
     * @description Whether a message in the open chat is pinned.
     *
     * @example
     * let label = if store.is_pinned(&wire_id) { "Unpin message" } else { "Pin message" };
     */
    pub fn is_pinned(&self, wire_id: &str) -> bool {
        self.active_pins()
            .any(|pin| pin.wire_id.as_str() == wire_id)
    }

    pub(super) fn forget_pin(&mut self, chat: &str, wire_id: &str) {
        self.next_pin_generation(chat);
        if let Some(pins) = self.pins.get_mut(chat) {
            pins.retain(|pin| pin.wire_id.as_str() != wire_id);
        }
    }

    pub(super) fn drop_ended_pins(&mut self, cx: &mut Context<Self>) {
        let now = now();
        let mut ended = false;
        for pins in self.pins.values_mut() {
            let before = pins.len();
            pins.retain(|pin| pin.ends > now);
            ended |= pins.len() != before;
        }
        if ended {
            self.changed(cx);
        }
    }

    fn next_pin_generation(&mut self, chat: &str) -> u64 {
        let generation = self.pin_generations.entry(chat.into()).or_default();
        *generation = generation.wrapping_add(1);
        *generation
    }

    pub(super) fn load_pins(&mut self, chat: &str, cx: &mut Context<Self>) {
        let id = chat.to_string();
        let query_id = id.clone();
        let path = self.db_path.clone();
        let generation = self.next_pin_generation(chat);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { db::read(&path, |db| load_pins(db, &query_id, now())) })
                .await;
            this.update(cx, |store, cx| store.apply_pins(id, generation, result, cx))
                .ok();
        })
        .detach();
    }

    fn apply_pins(
        &mut self,
        id: String,
        generation: u64,
        result: Result<Vec<Pin>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.pin_generations.get(id.as_str()) != Some(&generation) {
            return;
        }
        let pins = match result {
            Ok(pins) => pins,
            Err(error) => {
                log::error!("could not load the pinned messages: {error}");
                return;
            }
        };
        let shown = self.pins.entry(id.clone().into()).or_default();
        if *shown == pins {
            return;
        }
        *shown = pins;
        if self.current.as_deref() == Some(id.as_str()) {
            self.changed(cx);
        }
    }
}

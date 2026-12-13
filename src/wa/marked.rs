use std::sync::Arc;

use whatsapp_rust::PinDuration;
use whatsapp_rust::prelude::*;

use super::{Shared, store_locally, target_ref};
use crate::db;
use crate::marked::{self, PinChange, PinFor};

fn origin(state: &Shared, chat: &str, wire_id: &str) -> Result<(Option<Jid>, bool), String> {
    let (sender, from_me) = state
        .lock()
        .ok()
        .and_then(|state| db::message_origin(&state.db, chat, wire_id))
        .ok_or("the message is not stored on this computer")?;
    Ok((sender.parse::<Jid>().ok().filter(|_| !from_me), from_me))
}

pub(super) async fn star(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    wire_id: &str,
    starred: bool,
) -> Result<(), String> {
    let chat_jid = chat.parse::<Jid>().map_err(|error| error.to_string())?;
    let (sender, from_me) = origin(state, chat, wire_id)?;
    let target = target_ref(&chat_jid, wire_id, sender.as_ref(), from_me)
        .ok_or("this message cannot be starred")?;
    let actions = client.chat_actions();
    let done = if starred {
        actions.star_message(&target).await
    } else {
        actions.unstar_message(&target).await
    };
    done.map_err(|error| error.to_string())?;
    store_locally(state, |db| marked::set_star(db, chat, wire_id, starred))
}

pub(super) async fn pin(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    wire_id: &str,
    pinned_for: Option<PinFor>,
) -> Result<(), String> {
    let chat_jid = chat.parse::<Jid>().map_err(|error| error.to_string())?;
    let (sender, from_me) = origin(state, chat, wire_id)?;
    let target = target_ref(&chat_jid, wire_id, sender.as_ref(), from_me)
        .ok_or("this message cannot be pinned")?;
    let duration = pinned_for.map(|length| match length {
        PinFor::Day => PinDuration::Hours24,
        PinFor::Week => PinDuration::Days7,
        PinFor::Month => PinDuration::Days30,
    });
    let done = match duration {
        Some(duration) => client.pin_message(&target, duration).await,
        None => client.unpin_message(&target).await,
    };
    done.map_err(|error| error.to_string())?;
    let now = chrono::Local::now().timestamp();
    let change = PinChange::new(
        wire_id.to_string(),
        now,
        pinned_for.map_or(0, PinFor::seconds),
    );
    store_locally(state, |db| marked::save_pin(db, chat, &change))
}

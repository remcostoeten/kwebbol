use std::path::Path;
use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use rusqlite::Connection;
use whatsapp_rust::prelude::{Client, Jid, wa};
use whatsapp_rust::types::message::AddressingMode;
use whatsapp_rust::wacore_binary::JidExt;
use whatsapp_rust::{ClearChatOptions, Timestamp, message_range};

use super::chat_menu::target;
use super::{Inbound, Shared, media_dir, normalize, report, target_ref};
use crate::db::{self, Removed, StoredKey};

pub enum Removal {
    DeleteChat { chat: String },
    ClearChat { chat: String },
    DeleteMessage { chat: String, wire_id: String },
}

impl Removal {
    fn chat(&self) -> &str {
        match self {
            Self::DeleteChat { chat }
            | Self::ClearChat { chat }
            | Self::DeleteMessage { chat, .. } => chat,
        }
    }

    fn apply(&self, db: &Connection, until: i64) -> rusqlite::Result<Removed> {
        match self {
            Self::DeleteChat { chat } => db::delete_chat(db, chat, until),
            Self::ClearChat { chat } => db::clear_chat(db, chat, until, false),
            Self::DeleteMessage { chat, wire_id } => db::delete_message(db, chat, wire_id),
        }
    }
}

pub(super) async fn run(
    removal: Removal,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    let chat = removal.chat().to_string();
    let newest = state
        .lock()
        .ok()
        .and_then(|state| db::message_key(&state.db, &chat, None));
    if let Err(error) = tell_phone(&removal, newest.as_ref(), client, state).await {
        let problem =
            format!("Could not delete on your phone, so nothing was removed here: {error}");
        report(inbound, problem).await;
        inbound.send(Inbound::Restore(chat)).await.ok();
        return;
    }
    let until = chrono::Local::now()
        .timestamp()
        .max(newest.map_or(0, |newest| newest.ts));
    let removed = match state.lock() {
        Ok(state) => removal
            .apply(&state.db, until)
            .map_err(|error| error.to_string()),
        Err(_) => Err("local storage is unavailable".to_string()),
    };
    match removed {
        Ok(removed) => finish(inbound, chat, removed).await,
        Err(error) => {
            let problem = format!("Deleted on your phone, but not on this computer: {error}");
            report(inbound, problem).await;
            inbound.send(Inbound::Restore(chat)).await.ok();
        }
    }
}

async fn tell_phone(
    removal: &Removal,
    newest: Option<&StoredKey>,
    client: &Arc<Client>,
    state: &Shared,
) -> Result<(), String> {
    let jid = target(client, removal.chat())?;
    let actions = client.chat_actions();
    let sent = match removal {
        Removal::DeleteChat { .. } => {
            let range = range_to(client, &jid, newest).await;
            actions.delete_chat(&jid, false, range).await
        }
        Removal::ClearChat { .. } => {
            let range = range_to(client, &jid, newest).await;
            let options = ClearChatOptions::default();
            actions.clear_chat_with_options(&jid, options, range).await
        }
        Removal::DeleteMessage { chat, wire_id } => {
            let key = state
                .lock()
                .ok()
                .and_then(|state| db::message_key(&state.db, chat, Some(wire_id)))
                .ok_or("the message is not stored on this computer")?;
            let sender = author(client, &jid, &key).await;
            let message = target_ref(&jid, wire_id, sender.as_ref(), key.from_me)
                .ok_or("this message cannot be deleted")?;
            actions
                .delete_message_for_me(&message, false, Some(key.ts))
                .await
        }
    };
    sent.map_err(|error| error.to_string())
}

// A group may address its members by their hidden id, and the phone only finds the message under that one.
async fn author(client: &Arc<Client>, chat: &Jid, key: &StoredKey) -> Option<Jid> {
    if key.from_me {
        return None;
    }
    let sender = key.sender.parse::<Jid>().ok()?;
    if chat.is_group()
        && sender.is_pn()
        && client
            .groups()
            .fetch_metadata(chat)
            .await
            .is_ok_and(|group| group.addressing_mode == AddressingMode::Lid)
        && let Ok(Some(known)) = client.get_lid_pn_entry(&sender).await
    {
        return Some(Jid::lid(&*known.lid));
    }
    Some(sender)
}

async fn range_to(
    client: &Arc<Client>,
    chat: &Jid,
    newest: Option<&StoredKey>,
) -> Option<wa::sync_action_value::SyncActionMessageRange> {
    let newest = newest?;
    let sender = author(client, chat, newest).await;
    let message = target_ref(chat, &newest.wire_id, sender.as_ref(), newest.from_me)
        .map(|message| (message, newest.ts));
    Some(message_range(newest.ts, None, message))
}

pub(super) fn cutoff(
    range: Option<&wa::sync_action_value::SyncActionMessageRange>,
    acted: Option<Timestamp>,
) -> i64 {
    db::removal_cutoff(
        range.and_then(|range| range.last_message_timestamp),
        range.and_then(|range| range.last_system_message_timestamp),
        acted.map(|at| at.as_secs()),
    )
}

pub(super) async fn from_phone(
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    jid: &Jid,
    remove: impl FnOnce(&Connection, &str) -> rusqlite::Result<Removed>,
) {
    let removed = match state.lock() {
        Ok(state) => {
            let chat = normalize(&state.aliases, jid);
            remove(&state.db, &chat)
                .map(|removed| (chat, removed))
                .map_err(|error| error.to_string())
        }
        Err(_) => Err("local storage is unavailable".to_string()),
    };
    match removed {
        Ok((chat, removed)) => finish(inbound, chat, removed).await,
        Err(error) => {
            report(
                inbound,
                format!("Could not remove what you deleted on your phone: {error}"),
            )
            .await
        }
    }
}

async fn finish(inbound: &ChannelSender<Inbound>, chat: String, removed: Removed) {
    let cache = media_dir();
    for file in removed
        .files
        .iter()
        .map(Path::new)
        .filter(|file| file.starts_with(&cache))
    {
        std::fs::remove_file(file).ok();
    }
    inbound
        .send(Inbound::Removed {
            chat,
            wire_ids: removed.wire_ids,
            gone: removed.gone,
        })
        .await
        .ok();
}

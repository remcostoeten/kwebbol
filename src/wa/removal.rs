use std::path::Path;

use async_channel::Sender as ChannelSender;
use rusqlite::Connection;
use whatsapp_rust::Timestamp;
use whatsapp_rust::prelude::{Jid, wa};

use super::{Inbound, Shared, media_dir, normalize, report};
use crate::db::{self, Removed};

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

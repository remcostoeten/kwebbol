use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use whatsapp_rust::prelude::{Client, Jid};
use whatsapp_rust::types::events::Receipt;
use whatsapp_rust::wacore_binary::JidExt;

use super::{Inbound, Shared, normalize, remember_alias, skip_chat};
use crate::db;
use crate::model::Delivery;
use crate::receipts;

pub(super) async fn received(
    receipt: &Receipt,
    delivery: Delivery,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    let source = &receipt.source;
    if skip_chat(&source.chat) {
        return;
    }
    let ids: Vec<String> = receipt
        .message_ids
        .iter()
        .map(|id| id.to_string())
        .collect();
    let group = source.chat.is_group();
    let at = receipt.timestamp.as_secs();
    let read_at = if delivery == Delivery::Read { at } else { 0 };
    let Some((chat, unknown)) = state.with(|state| {
        if group && let Some(alt) = &source.sender_alt {
            remember_alias(state, &source.sender, alt).ok();
        }
        let chat = normalize(&state.aliases, &source.chat);
        let person = if group {
            normalize(&state.aliases, &source.sender)
        } else {
            chat.clone()
        };
        let own = person == state.me;
        if group && own {
            return None;
        }
        if !own {
            for id in &ids {
                if let Err(error) =
                    receipts::save_receipt(&state.db, &chat, id, &person, at, read_at)
                {
                    log::error!("could not keep a receipt: {error}");
                }
            }
        }
        let unknown: Vec<String> = ids
            .iter()
            .filter(|id| group && receipts::needs_audience(&state.db, &chat, id).unwrap_or(false))
            .cloned()
            .collect();
        Some((chat, unknown))
    }) else {
        return;
    };
    let people = if unknown.is_empty() {
        None
    } else {
        audience(client, state, &source.chat).await
    };
    let updates = state.with(|state| {
        if let Some(people) = &people {
            for id in &unknown {
                if let Err(error) = receipts::save_audience(&state.db, &chat, id, people) {
                    log::error!("could not keep who gets a message: {error}");
                }
            }
        }
        let (read, rest): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| {
            delivery == Delivery::Read
                && (!group || receipts::read_by_everyone(&state.db, &chat, id).unwrap_or(false))
        });
        let updates = [(read, Delivery::Read), (rest, Delivery::Delivered)];
        for (ids, delivery) in &updates {
            let (at, ids, delivery) = (chat.clone(), ids.clone(), *delivery);
            state
                .change(move |db| db::set_delivery(db, &at, &ids, delivery))
                .ok();
        }
        updates
    });
    for (ids, delivery) in updates {
        if !ids.is_empty() {
            let chat = chat.clone();
            inbound
                .send(Inbound::Receipt {
                    chat,
                    ids,
                    delivery,
                })
                .await
                .ok();
        }
    }
}

pub(super) fn gather(
    chat: String,
    wire_id: String,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    let (client, state, inbound) = (client.clone(), state.clone(), inbound.clone());
    tokio::spawn(async move {
        let group = chat.parse::<Jid>().ok().filter(|jid| jid.is_group());
        let needed = group.filter(|_| {
            state
                .with(|state| receipts::needs_audience(&state.db, &chat, &wire_id).unwrap_or(false))
        });
        let failed = match needed {
            Some(jid) => !audience(&client, &state, &jid).await.is_some_and(|people| {
                state.with(|state| {
                    receipts::save_audience(&state.db, &chat, &wire_id, &people).is_ok()
                })
            }),
            None => false,
        };
        inbound
            .send(Inbound::Recipients {
                chat,
                wire_id,
                failed,
            })
            .await
            .ok();
    });
}

async fn audience(client: &Arc<Client>, state: &Shared, group: &Jid) -> Option<Vec<String>> {
    let info = client
        .groups()
        .routing_info(group)
        .await
        .map_err(|error| log::error!("could not load who gets a group message: {error}"))
        .ok()?;
    Some(state.with(|state| {
        let mut people = Vec::new();
        for participant in &info.participants {
            if participant.is_lid()
                && let Some(phone) = info.phone_jid_for_lid_user(&participant.user)
            {
                remember_alias(state, participant, phone).ok();
            }
            let person = normalize(&state.aliases, participant);
            if person != state.me {
                people.push(person);
            }
        }
        people.sort();
        people.dedup();
        people
    }))
}

use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use gpui_kit::SharedString;
use whatsapp_rust::prelude::{Client, Jid};
use whatsapp_rust::types::events::GroupUpdate;
use whatsapp_rust::wacore::stanza::groups::{GroupNotificationAction, GroupParticipantInfo};

use super::{Inbound, Shared, State, name_group, normalize, report};
use crate::db::{self, ChatPatch, StoredMessage};
use crate::group_events::{GroupChange, Person, group_line};
use crate::model::{Delivery, Media, Message, Sender, local_time, phone_label};

pub(super) async fn changed(
    update: &GroupUpdate,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    let chat = update.group_jid.to_non_ad().to_string();
    let saved = match state.lock() {
        Ok(mut state) => record(&mut state, &chat, update).map_err(|error| error.to_string()),
        Err(_) => Err("local storage is unavailable".to_string()),
    };
    match saved {
        Ok(Some(stored)) => {
            let unnamed = state
                .lock()
                .ok()
                .and_then(|state| {
                    state
                        .db
                        .query_row(
                            "SELECT name = '' FROM chats WHERE jid = ?1",
                            [&chat],
                            |row| row.get(0),
                        )
                        .ok()
                })
                .unwrap_or(false);
            if unnamed {
                name_group(client, state, &chat).await;
            }
            inbound.send(Inbound::Messages(vec![stored])).await.ok();
            inbound.send(Inbound::Reload).await.ok();
        }
        Ok(None) => {}
        Err(error) => {
            let problem = format!("Could not save a change to a group: {error}");
            report(inbound, problem).await;
        }
    }
    if matches!(
        *update.action,
        GroupNotificationAction::Add { .. }
            | GroupNotificationAction::Remove { .. }
            | GroupNotificationAction::Promote { .. }
            | GroupNotificationAction::Demote { .. }
            | GroupNotificationAction::Modify { .. }
    ) {
        inbound.send(Inbound::MembersChanged(chat)).await.ok();
    }
}

fn record(
    state: &mut State,
    chat: &str,
    update: &GroupUpdate,
) -> rusqlite::Result<Option<StoredMessage>> {
    use GroupNotificationAction as Action;
    let change = match &*update.action {
        Action::Add { participants, .. } => GroupChange::Added(people(state, participants)),
        Action::Remove { participants, .. } => GroupChange::Removed(people(state, participants)),
        Action::Promote { participants, .. } => GroupChange::Promoted(people(state, participants)),
        Action::Demote { participants, .. } => GroupChange::Demoted(people(state, participants)),
        Action::Subject { subject, .. } => GroupChange::Renamed(subject.clone()),
        Action::Description { description, .. } => GroupChange::Described(description.clone()),
        _ => return Ok(None),
    };
    let actor = update.participant.as_ref().map(|jid| {
        person(
            state,
            jid,
            update.participant_pn.as_ref(),
            update.notify.as_deref(),
        )
    });
    let Some(line) = group_line(actor.as_ref(), &change) else {
        return Ok(None);
    };
    let at = update.timestamp.as_secs();
    let renamed = match change {
        GroupChange::Renamed(name) => Some(name),
        _ => None,
    };
    db::save_chat(
        &state.db,
        &ChatPatch {
            jid: chat.to_string(),
            name: renamed,
            group: true,
            pinned: None,
            muted: None,
            unread: None,
            last_ts: Some(at),
            archived: None,
            muted_until: None,
        },
    )?;
    let by_me = actor.as_ref().is_some_and(|actor| actor.me);
    let name = actor
        .as_ref()
        .map(|actor| actor.name.clone())
        .unwrap_or_default();
    let source = update
        .notification_id
        .clone()
        .unwrap_or_else(|| at.to_string());
    let stored = StoredMessage {
        chat: chat.to_string(),
        sender_name: if by_me { String::new() } else { name.clone() },
        keys: None,
        thumb: None,
        expires: 0,
        message: Message {
            id: 0,
            wire_id: Some(format!("group-{source}-{}", update.action_index).into()),
            sender: if by_me {
                Sender::Me
            } else {
                Sender::Contact(name.into())
            },
            sender_jid: actor.map(|actor| actor.jid.into()),
            sent_at: local_time(at),
            text: SharedString::default(),
            media: Media::Notice(line.into()),
            link: None,
            quote: None,
            delivery: if by_me {
                Delivery::Sent
            } else {
                Delivery::Read
            },
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        },
    };
    db::save_messages(&mut state.db, std::slice::from_ref(&stored))?;
    Ok(Some(stored))
}

fn people(state: &State, participants: &[GroupParticipantInfo]) -> Vec<Person> {
    participants
        .iter()
        .map(|participant| {
            person(
                state,
                &participant.jid,
                participant.phone_number.as_ref(),
                participant.display_name.as_deref(),
            )
        })
        .collect()
}

fn person(state: &State, jid: &Jid, phone: Option<&Jid>, called: Option<&str>) -> Person {
    let address = phone.map_or_else(
        || normalize(&state.aliases, jid),
        |phone| phone.to_non_ad().to_string(),
    );
    let saved: Option<String> = state
        .db
        .query_row("SELECT name FROM names WHERE jid = ?1", [&address], |row| {
            row.get(0)
        })
        .ok();
    let name = saved
        .or_else(|| called.map(str::to_string))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| phone_label(&address));
    Person {
        me: !state.me.is_empty() && address == state.me,
        jid: address,
        name,
    }
}

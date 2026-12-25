use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use gpui_kit::SharedString;
use whatsapp_rust::MemberLinkMode;
use whatsapp_rust::prelude::Client;

use super::chat_menu::target;
use super::{Inbound, Shared, participant_identity, report};
use crate::model::{GroupDetails, GroupMember, phone_label, tint_for};

pub enum InfoRequest {
    Group { chat: String },
    Leave { chat: String },
}

pub enum InfoAnswer {
    Group {
        chat: String,
        details: Option<GroupDetails>,
    },
    Left {
        chat: String,
        left: bool,
    },
}

pub(super) async fn run(
    request: InfoRequest,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    match request {
        InfoRequest::Group { chat } => {
            let (client, state, inbound) = (client.clone(), state.clone(), inbound.clone());
            tokio::spawn(async move {
                let details = group_details(&client, &state, &chat)
                    .await
                    .map_err(|error| eprintln!("could not load the group: {error}"))
                    .ok();
                answer(&inbound, InfoAnswer::Group { chat, details }).await;
            });
        }
        InfoRequest::Leave { chat } => {
            let left = leave(client, &chat).await;
            if let Err(error) = &left {
                report(inbound, format!("Could not leave the group: {error}")).await;
            }
            let left = left.is_ok();
            answer(inbound, InfoAnswer::Left { chat, left }).await;
        }
    }
}

async fn answer(inbound: &ChannelSender<Inbound>, answer: InfoAnswer) {
    inbound.send(Inbound::Info(answer)).await.ok();
}

async fn group_details(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
) -> Result<GroupDetails, String> {
    let jid = target(client, chat)?;
    let groups = client.groups();
    let mut meta = groups
        .fetch_metadata(&jid)
        .await
        .map_err(|error| error.to_string())?;
    groups.resolve_participant_addresses(&mut meta).await;
    let mut members: Vec<GroupMember> = {
        let state = state
            .lock()
            .map_err(|_| "local storage is unavailable".to_string())?;
        meta.participants
            .iter()
            .map(|participant| {
                let (address, name) = participant_identity(&state, participant);
                let me = address == state.me;
                let number = if address.ends_with("@s.whatsapp.net") {
                    phone_label(&address).into()
                } else {
                    SharedString::default()
                };
                GroupMember {
                    name: if me { "You".into() } else { name.into() },
                    number,
                    tint: tint_for(&address),
                    admin: participant.is_admin(),
                    me,
                }
            })
            .collect()
    };
    members.sort_by_cached_key(|member| (!member.me, !member.admin, member.name.to_lowercase()));
    let mine = members.iter().find(|member| member.me);
    let may_share = mine
        .is_some_and(|mine| mine.admin || meta.member_link_mode != Some(MemberLinkMode::AdminLink));
    // WhatsApp refuses the link to anyone who may not share it.
    let invite_link = if may_share {
        groups.get_invite_link(&jid, false).await.ok()
    } else {
        None
    };
    Ok(GroupDetails {
        description: meta.description.unwrap_or_default().into(),
        members,
        invite_link: invite_link.map(SharedString::from),
    })
}

async fn leave(client: &Arc<Client>, chat: &str) -> Result<(), String> {
    let jid = target(client, chat)?;
    client
        .groups()
        .leave(jid)
        .await
        .map_err(|error| error.to_string())
}

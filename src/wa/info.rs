use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use gpui_kit::SharedString;
use whatsapp_rust::prelude::Client;
use whatsapp_rust::{JoinGroupResult, MemberLinkMode};

use super::chat_menu::target;
use super::{Inbound, Shared, participant_identity, report};
use crate::model::{GroupDetails, GroupInvite, GroupMember, phone_label, tint_for};

pub enum InfoRequest {
    Group { chat: String },
    Leave { chat: String },
    Invite { code: String },
    Join { code: String },
}

pub enum Membership {
    Joined(String),
    Requested,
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
    Invite {
        code: String,
        group: Option<GroupInvite>,
    },
    Joined {
        code: String,
        membership: Option<Membership>,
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
        InfoRequest::Invite { code } => {
            let (client, inbound) = (client.clone(), inbound.clone());
            tokio::spawn(async move {
                let group = group_invite(&client, &code)
                    .await
                    .map_err(|error| eprintln!("could not look up a group invite: {error}"))
                    .ok();
                answer(&inbound, InfoAnswer::Invite { code, group }).await;
            });
        }
        InfoRequest::Join { code } => {
            let (client, state, inbound) = (client.clone(), state.clone(), inbound.clone());
            tokio::spawn(async move {
                let membership = join(&client, &state, &code)
                    .await
                    .map_err(|error| eprintln!("could not join a group: {error}"))
                    .ok();
                answer(&inbound, InfoAnswer::Joined { code, membership }).await;
            });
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

async fn group_invite(client: &Arc<Client>, code: &str) -> Result<GroupInvite, String> {
    let meta = client
        .groups()
        .get_invite_info(code)
        .await
        .map_err(|error| error.to_string())?;
    let listed = u32::try_from(meta.participants.len()).unwrap_or(u32::MAX);
    Ok(GroupInvite {
        name: meta
            .subject
            .filter(|subject| !subject.is_empty())
            .unwrap_or_else(|| "Group without a name".to_string())
            .into(),
        members: meta.participant_count.unwrap_or(listed),
    })
}

async fn join(client: &Arc<Client>, state: &Shared, code: &str) -> Result<Membership, String> {
    match client.groups().join_with_invite_code(code).await {
        Ok(JoinGroupResult::Joined(jid)) => Ok(Membership::Joined(jid.to_non_ad().to_string())),
        Ok(JoinGroupResult::PendingApproval(_)) => Ok(Membership::Requested),
        // WhatsApp refuses an invite to a group you are already in.
        Err(error) => own_group(client, state, code)
            .await
            .map(Membership::Joined)
            .ok_or_else(|| error.to_string()),
    }
}

async fn own_group(client: &Arc<Client>, state: &Shared, code: &str) -> Option<String> {
    let groups = client.groups();
    let invited = groups.get_invite_info(code).await.ok()?;
    let mut meta = groups.fetch_metadata(&invited.id).await.ok()?;
    groups.resolve_participant_addresses(&mut meta).await;
    let state = state.lock().ok()?;
    meta.participants
        .iter()
        .any(|participant| participant_identity(&state, participant).0 == state.me)
        .then(|| meta.id.to_non_ad().to_string())
}

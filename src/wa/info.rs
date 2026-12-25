use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use gpui_kit::SharedString;
use whatsapp_rust::prelude::{Client, Jid};
use whatsapp_rust::{GroupLookupResult, JoinGroupResult, MemberLinkMode};

use super::chat_menu::target;
use super::{Inbound, Shared, participant_identity, report};
use crate::model::{CommonGroup, GroupDetails, GroupInvite, GroupMember, phone_label, tint_for};

pub enum InfoRequest {
    Group { chat: String },
    Leave { chat: String },
    Invite { code: String },
    Join { code: String },
    Contact { chat: String },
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
    About {
        chat: String,
        about: Option<String>,
    },
    CommonGroups {
        chat: String,
        groups: Option<Vec<CommonGroup>>,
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
        InfoRequest::Contact { chat } => {
            tokio::spawn(report_about(client.clone(), chat.clone(), inbound.clone()));
            tokio::spawn(report_common_groups(client.clone(), chat, inbound.clone()));
        }
    }
}

async fn report_about(client: Arc<Client>, chat: String, inbound: ChannelSender<Inbound>) {
    let about = about(&client, &chat)
        .await
        .map_err(|error| eprintln!("could not load an about text: {error}"))
        .ok();
    answer(&inbound, InfoAnswer::About { chat, about }).await;
}

async fn report_common_groups(client: Arc<Client>, chat: String, inbound: ChannelSender<Inbound>) {
    let groups = common_groups(&client, &chat)
        .await
        .map_err(|error| eprintln!("could not load the groups in common: {error}"))
        .ok();
    answer(&inbound, InfoAnswer::CommonGroups { chat, groups }).await;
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

pub(super) async fn about(client: &Arc<Client>, chat: &str) -> Result<String, String> {
    let jid = target(client, chat)?;
    let found = client
        .contacts()
        .get_user_info(std::slice::from_ref(&jid))
        .await
        .map_err(|error| error.to_string())?;
    Ok(found
        .into_values()
        .next()
        .and_then(|info| info.status)
        .unwrap_or_default())
}

async fn common_groups(client: &Arc<Client>, chat: &str) -> Result<Vec<CommonGroup>, String> {
    let jid = target(client, chat)?;
    let mut wanted = vec![jid.to_non_ad()];
    if let Ok(Some(known)) = client.get_lid_pn_entry(&jid).await {
        wanted.push(Jid::pn(&*known.phone_number));
        wanted.push(Jid::lid(&*known.lid));
    }
    let groups = client.groups();
    let ids: Vec<Jid> = groups
        .list_participating()
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|group| group.id)
        .collect();
    let lookups = groups
        .fetch_metadata_batch(&ids)
        .await
        .map_err(|error| error.to_string())?;
    let mut common = Vec::new();
    for lookup in lookups {
        let meta = match lookup {
            GroupLookupResult::Found(meta) => *meta,
            // A large group comes without its members and has to be asked on its own.
            GroupLookupResult::Truncated { id, .. } => match groups.fetch_metadata(&id).await {
                Ok(meta) => meta,
                Err(error) => {
                    eprintln!("could not load a large group: {error}");
                    continue;
                }
            },
            _ => continue,
        };
        let shared = meta.participants.iter().any(|participant| {
            [
                Some(&participant.jid),
                participant.phone_number.as_ref(),
                participant.lid.as_ref(),
            ]
            .into_iter()
            .flatten()
            .any(|address| wanted.contains(&address.to_non_ad()))
        });
        if shared && !meta.is_parent_group {
            common.push(CommonGroup {
                jid: meta.id.to_non_ad().to_string().into(),
                name: meta
                    .subject
                    .filter(|subject| !subject.is_empty())
                    .unwrap_or_else(|| "Group without a name".to_string())
                    .into(),
            });
        }
    }
    common.sort_by_cached_key(|group| group.name.to_lowercase());
    Ok(common)
}

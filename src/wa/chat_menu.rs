use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use whatsapp_rust::prelude::{Client, Jid};
use whatsapp_rust::{BlockingError, SpamFlow, SpamReportRequest};

use super::{Inbound, Shared, normalize, report, store_locally};
use crate::db;

pub enum MenuRequest {
    SetTimer { chat: String, seconds: u32 },
    CheckTimer { chat: String },
    FetchBlocked,
    Block { chat: String, blocked: bool },
    Report { chat: String, block: bool },
}

pub enum MenuAnswer {
    Timer { chat: String, seconds: u32 },
    TimerLocked { chat: String, locked: bool },
    BlockedPeople(Vec<String>),
    Blocked { chat: String, blocked: bool },
    Reported { chat: String, sent: bool },
}

pub(super) async fn run(
    request: MenuRequest,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    match request {
        MenuRequest::SetTimer { chat, seconds } => {
            match set_timer(client, &chat, seconds).await {
                Ok(()) => {
                    if let Err(error) =
                        store_locally(state, |db| db::set_chat_timer(db, &chat, seconds))
                    {
                        report(
                            inbound,
                            format!(
                                "The timer changed but could not be saved on this computer: {error}"
                            ),
                        )
                        .await;
                    }
                }
                Err(error) => {
                    report(
                        inbound,
                        format!("Could not change the timer, so the old one stays: {error}"),
                    )
                    .await
                }
            }
            let seconds = state
                .lock()
                .map(|state| db::chat_timer(&state.db, &chat))
                .unwrap_or(0);
            answer(inbound, MenuAnswer::Timer { chat, seconds }).await;
        }
        MenuRequest::CheckTimer { chat } => {
            let client = client.clone();
            let state = state.clone();
            let inbound = inbound.clone();
            tokio::spawn(async move {
                if let Some(locked) = timer_locked(&client, &state, &chat).await {
                    answer(&inbound, MenuAnswer::TimerLocked { chat, locked }).await;
                }
            });
        }
        MenuRequest::FetchBlocked => {
            if let Some(people) = blocked_people(client, state).await {
                answer(inbound, MenuAnswer::BlockedPeople(people)).await;
            }
        }
        MenuRequest::Block { chat, blocked } => {
            let done = set_blocked(client, &chat, blocked).await;
            let blocked = if done.is_ok() { blocked } else { !blocked };
            if let Err(error) = done {
                let action = if blocked { "unblock" } else { "block" };
                report(inbound, format!("Could not {action} this person: {error}")).await;
            }
            answer(inbound, MenuAnswer::Blocked { chat, blocked }).await;
        }
        MenuRequest::Report { chat, block } => {
            let mut problems = Vec::new();
            let sent = send_report(client, state, &chat).await;
            if let Err(error) = &sent {
                problems.push(format!("Could not send the report: {error}."));
            }
            if block {
                match set_blocked(client, &chat, true).await {
                    Ok(()) => {
                        let chat = chat.clone();
                        answer(
                            inbound,
                            MenuAnswer::Blocked {
                                chat,
                                blocked: true,
                            },
                        )
                        .await;
                    }
                    Err(error) => problems.push(format!("Could not block this person: {error}.")),
                }
            }
            if !problems.is_empty() {
                report(inbound, problems.join(" ")).await;
            }
            answer(
                inbound,
                MenuAnswer::Reported {
                    chat,
                    sent: sent.is_ok(),
                },
            )
            .await;
        }
    }
}

async fn answer(inbound: &ChannelSender<Inbound>, answer: MenuAnswer) {
    inbound.send(Inbound::ChatMenu(answer)).await.ok();
}

pub(super) fn target(client: &Client, chat: &str) -> Result<Jid, String> {
    if !client.is_logged_in() {
        return Err("Kwebbol is not connected to WhatsApp, try again in a moment".to_string());
    }
    chat.parse::<Jid>().map_err(|error| error.to_string())
}

async fn set_timer(client: &Arc<Client>, chat: &str, seconds: u32) -> Result<(), String> {
    let jid = target(client, chat)?;
    if chat.ends_with("@g.us") {
        let changed = client.groups().set_ephemeral(jid, seconds).await;
        return changed.map_err(|error| error.to_string());
    }
    let sent = client.set_chat_disappearing_timer(jid, seconds).await;
    sent.map(|_| ()).map_err(|error| error.to_string())
}

async fn timer_locked(client: &Arc<Client>, state: &Shared, chat: &str) -> Option<bool> {
    let jid = chat.parse::<Jid>().ok()?;
    let meta = client
        .groups()
        .fetch_metadata(&jid)
        .await
        .map_err(|error| eprintln!("could not load the group settings: {error}"))
        .ok()?;
    let state = state.lock().ok()?;
    let admin = meta
        .participants
        .iter()
        .filter(|person| person.is_admin())
        .any(|person| {
            let address = person
                .phone_number
                .as_ref()
                .map(|phone| phone.to_non_ad().to_string())
                .unwrap_or_else(|| normalize(&state.aliases, &person.jid));
            address == state.me
        });
    Some(meta.is_locked && !admin)
}

async fn blocked_people(client: &Arc<Client>, state: &Shared) -> Option<Vec<String>> {
    let entries = client
        .blocking()
        .get_blocklist()
        .await
        .map_err(|error| eprintln!("could not load the blocked people: {error}"))
        .ok()?;
    let mut people = Vec::new();
    for entry in &entries {
        if let Ok(Some(known)) = client.get_lid_pn_entry(&entry.jid).await {
            people.push(Jid::pn(&*known.phone_number).to_string());
            people.push(Jid::lid(&*known.lid).to_string());
        }
    }
    let state = state.lock().ok()?;
    people.extend(
        entries
            .iter()
            .map(|entry| normalize(&state.aliases, &entry.jid)),
    );
    Some(people)
}

async fn set_blocked(client: &Arc<Client>, chat: &str, blocked: bool) -> Result<(), String> {
    let jid = target(client, chat)?;
    let blocking = client.blocking();
    let done = if blocked {
        blocking.block(&jid).await
    } else {
        blocking.unblock(&jid).await
    };
    done.map_err(|error| match error {
        BlockingError::InvalidJid(_) => {
            "WhatsApp has not shared enough about this person yet, do it on your phone instead"
                .to_string()
        }
        error => error.to_string(),
    })
}

async fn send_report(client: &Arc<Client>, state: &Shared, chat: &str) -> Result<(), String> {
    let from = target(client, chat)?;
    let (message_id, sent_at) = state
        .lock()
        .ok()
        .and_then(|state| db::last_received(&state.db, chat))
        .ok_or("there is no message from this person on this computer")?;
    let request = SpamReportRequest {
        message_id,
        message_timestamp: u64::try_from(sent_at).unwrap_or_default(),
        from_jid: Some(from),
        spam_flow: SpamFlow::ContactInfo,
        ..Default::default()
    };
    let sent = client.send_spam_report(request).await;
    sent.map(|_| ()).map_err(|error| error.to_string())
}

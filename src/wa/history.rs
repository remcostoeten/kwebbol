use super::*;

pub(super) async fn save_history(
    history: Box<LazyHistorySync>,
    erased: u64,
    client: Arc<Client>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
) {
    let progress = history.progress();
    let database = state.clone();
    let imported = tokio::task::spawn_blocking(move || {
        let _turn = database.importing.blocking_lock();
        let failure = history.get().and_then(|parsed| import_history(&database, erased, parsed));
        let votes = database.with(|state| state.history_written(erased));
        (failure, votes)
    })
    .await;
    if let Ok((failure, votes)) = imported {
        for vote in votes {
            record_vote(&client, &state, vote).await;
        }
        if let Some(error) = failure {
            report(&inbound, format!("Some older messages could not be saved: {error}")).await;
        }
    }
    inbound.send(Inbound::History).await.ok();
    if progress.is_none_or(|p| p >= 100) {
        inbound.send(Inbound::Synced).await.ok();
    }
}

pub(super) fn import_history(database: &Database, erased: u64, history: &wa::HistorySync) -> Option<rusqlite::Error> {
    let mut failure = None;
    let mut keep = |result: rusqlite::Result<()>| {
        if let Err(error) = result {
            failure.get_or_insert(error);
        }
    };
    for mappings in history.phone_number_to_lid_mappings.chunks(HISTORY_BATCH) {
        let saved = database.history_part(erased, |state| {
            for mapping in mappings {
                if let (Some(pn), Some(lid)) = (&mapping.pn_jid, &mapping.lid_jid)
                    && let (Ok(pn), Ok(lid)) = (pn.parse::<Jid>(), lid.parse::<Jid>())
                {
                    keep(remember_alias(state, &lid, &pn));
                }
            }
        });
        if let Some(saved) = saved {
            keep(saved);
        }
    }
    for pushnames in history.pushnames.chunks(HISTORY_BATCH) {
        let saved = database.history_part(erased, |state| {
            for push in pushnames {
                if let (Some(id), Some(name)) = (&push.id, &push.pushname)
                    && let Ok(jid) = id.parse::<Jid>()
                {
                    let jid = normalize(&state.aliases, &jid);
                    keep(db::save_name(&state.db, &jid, name, NameRank::PushName));
                }
            }
        });
        if let Some(saved) = saved {
            keep(saved);
        }
    }
    let saved = database.history_part(erased, |state| {
        for sticker in &history.recent_stickers {
            let Some(sha) = sticker.file_sha256.clone() else {
                continue;
            };
            let file = crate::stickers::StickerFile {
                sha,
                direct_path: sticker.direct_path.clone().unwrap_or_default(),
                media_key: sticker.media_key.clone().unwrap_or_default(),
                enc_sha: sticker.file_enc_sha256.clone(),
                length: sticker.file_length.unwrap_or(0),
                mime: sticker.mimetype.clone().unwrap_or_else(|| "image/webp".to_string()),
                width: sticker.width.unwrap_or(0),
                height: sticker.height.unwrap_or(0),
            };
            let used = crate::stickers::millis(sticker.last_sticker_sent_ts.unwrap_or(0)).max(1);
            keep(crate::stickers::save_sticker(&state.db, &file, None));
            keep(crate::stickers::mark_used(&state.db, &file.sha, used));
        }
    });
    if let Some(saved) = saved {
        keep(saved);
    }
    let now = chrono::Local::now().timestamp();
    let mut conversations = history.conversations.iter().peekable();
    while conversations.peek().is_some() {
        let saved = database.history_part(erased, |state| {
            let mut written = 0;
            for conversation in conversations.by_ref() {
                written += import_conversation(state, conversation, now, &mut keep);
                if written >= HISTORY_BATCH {
                    break;
                }
            }
        });
        match saved {
            Some(saved) => keep(saved),
            None => break,
        }
    }
    failure
}

pub(super) fn import_conversation(
    state: &mut State,
    conversation: &wa::Conversation,
    now: i64,
    keep: &mut impl FnMut(rusqlite::Result<()>),
) -> usize {
    let Ok(raw) = conversation.id.parse::<Jid>() else {
        return 0;
    };
    if skip_chat(&raw) {
        return 0;
    }
    if let Some(pn) = conversation.pn_jid.as_ref().and_then(|pn| pn.parse::<Jid>().ok()) {
        keep(remember_alias(state, &raw, &pn));
    }
    let chat = normalize(&state.aliases, &raw);
    let group = raw.is_group();
    let name = conversation
        .name
        .clone()
        .or_else(|| conversation.display_name.clone())
        .filter(|n| !n.is_empty());
    let mute = conversation.mute_end_time.map(|end| (end != 0, mute_end(end as i64)));
    let muted = mute.map(|(muted, until)| is_muted(muted, until, now));
    let muted_until = mute.and_then(|(_, until)| until);
    let mut stored = Vec::new();
    let mut later = Vec::new();
    let mut last_ts = conversation.conversation_timestamp.map(|t| t as i64);
    for item in &conversation.messages {
        let Some(info) = item.message.as_option() else {
            continue;
        };
        for change in pins_in_history(info) {
            keep(note_pin(&state.db, &chat, &change));
        }
        if let (Some(true), Some(id)) = (info.starred, &info.key.id) {
            keep(note_star(&state.db, &chat, id));
        }
        let Some(message) = info.message.as_option() else {
            continue;
        };
        let mut content = match parse(message) {
            Parsed::Content(content)
                if matches!(content.media, Media::Unsupported) && info.message_stub_type.is_some() =>
            {
                continue;
            }
            Parsed::Content(content) => content,
            Parsed::Skip => continue,
            other => {
                later.push(other);
                continue;
            }
        };
        let key = &info.key;
        let Some(id) = key.id.clone() else {
            continue;
        };
        let from_me = key.from_me.unwrap_or(false);
        let ts = info.message_timestamp.map(|t| t as i64).unwrap_or(0);
        last_ts = Some(last_ts.unwrap_or(0).max(ts));
        if let Media::LiveLocation(live) = &mut content.media {
            let shared = info.duration.filter(|seconds| *seconds > 0);
            live.until = shared.map(|seconds| local_time(ts + i64::from(seconds)));
            if let Some(last) = info.final_live_location.as_option() {
                live.stopped = true;
                live.lat = last.degrees_latitude.unwrap_or(live.lat);
                live.lng = last.degrees_longitude.unwrap_or(live.lng);
            }
        }
        let timer = if content.timer > 0 { content.timer } else { info.ephemeral_duration.unwrap_or(0) };
        let expires = db::expires_at(ts, timer);
        if expires > 0 && expires <= now {
            continue;
        }
        let sender_raw = if group {
            key.participant.clone().or_else(|| info.participant.clone())
        } else if from_me {
            None
        } else {
            Some(chat.clone())
        };
        let sender_jid = sender_raw.as_ref().map(|raw| {
            raw.parse::<Jid>()
                .map(|jid| normalize(&state.aliases, &jid))
                .unwrap_or_else(|_| raw.clone())
        });
        let push_name = info.push_name.clone().unwrap_or_default();
        if let (false, Some(jid)) = (from_me, &sender_jid) {
            keep(db::save_name(&state.db, jid, &push_name, NameRank::PushName));
        }
        let delivery = match info.status.map(|status| status as i32) {
            Some(5) | Some(6) => Delivery::Read,
            Some(4) => Delivery::Delivered,
            _ => Delivery::Sent,
        };
        if let Some(poll) = &content.poll {
            let creator = if from_me {
                state.me.clone()
            } else {
                sender_jid.clone().unwrap_or_else(|| chat.clone())
            };
            let secret = poll.secret.clone().or_else(|| info.message_secret.clone());
            keep(db::save_poll(
                &state.db,
                &chat,
                &id,
                &db::StoredPoll {
                    question: poll.question.clone(),
                    options: poll.options.clone(),
                    selectable: poll.selectable,
                    secret,
                    creator,
                },
            ));
            for update in &info.poll_updates {
                let Some(vote) = update.vote.as_option() else {
                    continue;
                };
                let key = update.poll_update_message_key.as_option();
                let voter = history_actor(state, &chat, group, key);
                keep(db::save_vote(&state.db, &chat, &id, &voter, &vote.selected_options));
            }
        }
        for reaction in &info.reactions {
            let voter = history_actor(state, &chat, group, reaction.key.as_option());
            let emoji = reaction.text.clone().unwrap_or_default();
            keep(db::save_reaction(&state.db, &chat, &id, &voter, &emoji));
        }
        if from_me {
            for receipt in &info.user_receipt {
                let Ok(jid) = receipt.user_jid.parse::<Jid>() else {
                    continue;
                };
                let person = if group { normalize(&state.aliases, &jid) } else { chat.clone() };
                if group && person == state.me {
                    continue;
                }
                let read_at = receipt.read_timestamp.or(receipt.played_timestamp).unwrap_or(0);
                let delivered_at = receipt.receipt_timestamp.unwrap_or(read_at);
                keep(crate::receipts::save_receipt(&state.db, &chat, &id, &person, delivered_at, read_at));
            }
        }
        let attachment = attachment_of(&content);
        let quote = content.quote.map(|(target, participant, text)| Quote {
            target: target.map(Into::into),
            sender: quote_sender(state, participant.as_deref()),
            text: text.into(),
        });
        let (text, mentions) = resolve_mentions(state, content.text, &content.mentions);
        stored.push(StoredMessage {
            chat: chat.clone(),
            sender_name: push_name.clone(),
            keys: content.keys,
            thumb: content.thumb,
            expires,
            message: Message {
                id: 0,
                wire_id: Some(id.into()),
                sender: if from_me {
                    Sender::Me
                } else {
                    Sender::Contact(push_name.into())
                },
                sender_jid: sender_jid.map(Into::into),
                sent_at: local_time(ts),
                text: text.into(),
                media: content.media,
                link: content.link,
                quote,
                delivery: if from_me { delivery } else { Delivery::Read },
                attachment,
                edited: false,
                revoked: false,
                reactions: Vec::new(),
                mentions,
                starred: false,
            },
        });
    }
    let unread = state.unread_after_history(&chat, conversation.unread_count);
    keep(db::save_chat(
        &state.db,
        &ChatPatch {
            jid: chat.clone(),
            name,
            group,
            pinned: conversation.pinned.map(|p| p > 0),
            muted,
            unread,
            last_ts,
            archived: conversation.archived,
            muted_until,
        },
    ));
    if let Some(seconds) = conversation.ephemeral_expiration {
        keep(db::set_chat_timer(&state.db, &chat, seconds));
    }
    keep(db::save_messages(&mut state.db, &stored));
    let written = 1 + stored.len() + later.len();
    for change in later {
        match change {
            Parsed::Edit { target, text } => {
                keep(db::apply_edit(&state.db, &chat, &target, &text));
            }
            Parsed::Revoke { target } => {
                keep(db::apply_revoke(&state.db, &chat, &target, crate::plus::current().keep_deleted));
            }
            _ => {}
        }
    }
    written
}

pub(super) fn history_actor(state: &State, chat: &str, group: bool, key: Option<&wa::MessageKey>) -> String {
    let Some(key) = key else {
        return chat.to_string();
    };
    if key.from_me.unwrap_or(false) {
        return "me".to_string();
    }
    let raw = if group { key.participant.clone() } else { Some(chat.to_string()) };
    raw.and_then(|raw| raw.parse::<Jid>().ok())
        .map(|jid| normalize(&state.aliases, &jid))
        .unwrap_or_else(|| chat.to_string())
}

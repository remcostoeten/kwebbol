use super::*;

pub(super) async fn handle(
    event: Arc<Event>,
    client: Arc<Client>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
    logged_out: Arc<std::sync::atomic::AtomicBool>,
    calls: Calls,
) {
    match &*event {
        Event::PairingQrCode(qr) => {
            inbound.send(Inbound::Qr(qr.code.clone())).await.ok();
        }
        Event::PairingCode(pairing) => {
            let (code, valid_for) = (pairing.code.clone(), pairing.timeout);
            inbound.send(Inbound::LinkCode { code, valid_for }).await.ok();
        }
        Event::PairingCodeError(failed) => {
            log::error!("could not link with a code: {}", failed.error);
            let problem = link_code_problem(failed.rejection).to_string();
            inbound.send(Inbound::LinkCodeFailed(problem)).await.ok();
        }
        Event::PairingCodeRefresh(_) => {
            let problem = "That code no longer works. Get a new one.".to_string();
            inbound.send(Inbound::LinkCodeFailed(problem)).await.ok();
        }
        Event::PairSuccess(_) => {
            state.with(|state| {
                db::set_meta(&state.db, "linked", "1").ok();
                // A new link gets your name with its first sync.
                db::set_meta(&state.db, "name_asked", "1").ok();
            });
            inbound.send(Inbound::Linked).await.ok();
        }
        Event::Connected(_) => {
            state.with(|state| {
                db::set_meta(&state.db, "linked", "1").ok();
                if let Some(me) = client.pn() {
                    if let Some(lid) = client.lid() {
                        remember_alias(state, &lid, &me).ok();
                    }
                    let me = me.to_non_ad_string();
                    db::set_meta(&state.db, "me_jid", &me).ok();
                    state.me = me;
                }
            });
            inbound.send(Inbound::Linked).await.ok();
            inbound.send(Inbound::Online).await.ok();
            announce_presence(&client, crate::plus::current().hide_online).await;
            let name = client.push_name();
            if !name.is_empty() && name != UNNAMED {
                inbound.send(Inbound::Me(name)).await.ok();
            }
            if profile::name_missing(&state) {
                tokio::spawn(profile::recover_name(client.clone(), state.clone()));
            }
        }
        Event::SelfPushNameUpdated(update) => {
            if !update.new_name.is_empty() && update.new_name != UNNAMED {
                profile::remember_name(&state, &update.new_name);
                let name = update.new_name.clone();
                inbound.send(Inbound::Me(name)).await.ok();
            }
        }
        Event::Disconnected(_) => {
            inbound.send(Inbound::Connecting).await.ok();
        }
        Event::ConnectFailure(_)
        | Event::StreamError(_)
        | Event::PairError(_)
        | Event::QrScannedWithoutMultidevice(_) => {
            match &*event {
                Event::PairError(error) => log::error!("linking failed: {}", error.error),
                Event::StreamError(error) => log::error!("WhatsApp stream error: {}", error.code),
                _ => {}
            }
            if let Some(Failure::Passes(message)) = failure(&event) {
                inbound.send(Inbound::Trouble(message)).await.ok();
            }
        }
        Event::LoggedOut(_) => {
            logged_out.store(true, std::sync::atomic::Ordering::SeqCst);
            if let Err(error) = state.with(State::erase) {
                report(&inbound, format!("Could not remove your local messages: {error}")).await;
            }
            inbound.send(Inbound::LoggedOut).await.ok();
        }
        Event::Messages(batch) => {
            let live = match state.with(|state| live_messages(state, batch)) {
                Ok(live) => live,
                Err(error) => {
                    log::error!("could not save incoming messages: {error}");
                    inbound.send(Inbound::Error(format!("Could not process incoming messages: {error}"))).await.ok();
                    return;
                }
            };
            for group in &live.new_groups {
                name_group(&client, &state, group).await;
            }
            if !live.stored.is_empty() {
                inbound.send(Inbound::Messages(live.stored)).await.ok();
            }
            if !live.changes.is_empty() {
                inbound.send(Inbound::Changed(live.changes)).await.ok();
            }
            let mut threads = live.threads;
            for vote in live.votes {
                if let Some(chat) = record_vote(&client, &state, vote).await {
                    threads.push(chat);
                }
            }
            threads.sort();
            threads.dedup();
            for chat in threads {
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            if live.unknown_chat || live.timer_changed {
                inbound.send(Inbound::Reload).await.ok();
            }
        }
        Event::Receipt(receipt) => {
            let delivery = match receipt.r#type {
                ReceiptType::Delivered => Delivery::Delivered,
                ReceiptType::Read | ReceiptType::Played => Delivery::Read,
                _ => return,
            };
            receipts::received(receipt, delivery, &client, &state, &inbound).await;
        }
        Event::FavoriteStickerUpdate(update) => {
            stickers::favorite_from_phone(update, &state, &inbound).await;
        }
        Event::RemoveRecentStickerUpdate(update) => {
            stickers::removed_from_phone(update, &state, &inbound).await;
        }
        Event::ChatPresence(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.source.chat));
            let typing = !matches!(update.state, ChatActivity::Idle);
            inbound.send(Inbound::Typing { chat, typing }).await.ok();
        }
        Event::HistorySync(history) => {
            let progress = history.progress();
            inbound.send(Inbound::Syncing(progress)).await.ok();
            let erased = state.with(State::expect_history);
            // Its own task keeps the few event workers free for messages and calls.
            let history = history.clone();
            tokio::spawn(save_history(history, erased, client.clone(), state.clone(), inbound.clone()));
        }
        Event::OfflineSyncCompleted(_) => {
            inbound.send(Inbound::Synced).await.ok();
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::ContactUpdate(update) => {
            state.with(|state| {
                let jid = update.jid.to_non_ad().to_string();
                let name = update
                    .action
                    .full_name
                    .clone()
                    .or_else(|| update.action.first_name.clone())
                    .unwrap_or_default();
                db::save_name(&state.db, &jid, &name, NameRank::Contact).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::Presence(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.from));
            let text = match update.status {
                PresenceStatus::Available => Some("online".to_string()),
                _ => update.last_seen.map(|seen| {
                    let at = local_time(seen.as_secs());
                    let day = if at.date() == chrono::Local::now().date_naive() {
                        "today".to_string()
                    } else {
                        at.format("%-d %b").to_string()
                    };
                    format!("last seen {day} at {}", at.format("%H:%M"))
                }),
            };
            inbound.send(Inbound::Presence { chat, text }).await.ok();
        }
        Event::DeleteChatUpdate(update) => {
            let until = removal::cutoff(
                update.action.message_range.as_option(),
                update.action_timestamp,
            );
            removal::from_phone(&state, &inbound, &update.jid, move |db, chat| {
                db::delete_chat(db, chat, until, 0)
            })
            .await;
        }
        Event::ClearChatUpdate(update) => {
            let until = removal::cutoff(
                update.action.message_range.as_option(),
                update.action_timestamp,
            );
            let delete_starred = update.delete_starred;
            removal::from_phone(&state, &inbound, &update.jid, move |db, chat| {
                db::clear_chat(db, chat, until, 0, delete_starred)
            })
            .await;
        }
        Event::DeleteMessageForMeUpdate(update) => {
            let message_id = update.message_id.clone();
            removal::from_phone(&state, &inbound, &update.chat_jid, move |db, chat| {
                db::delete_message(db, chat, &message_id)
            })
            .await;
        }
        Event::GroupUpdate(update) => groups::changed(update, &client, &state, &inbound).await,
        Event::PictureUpdate(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.jid));
            tokio::spawn(picture_changed(
                client.clone(),
                state.clone(),
                inbound.clone(),
                chat,
                update.removed,
            ));
        }
        Event::UserAboutUpdate(update) => {
            let chat = state.with(|state| normalize(&state.aliases, &update.jid));
            let about = Some(update.status.clone());
            inbound
                .send(Inbound::Info(InfoAnswer::About { chat, about }))
                .await
                .ok();
        }
        Event::ArchiveUpdate(update) => {
            state.with(|state| {
                let chat = normalize(&state.aliases, &update.jid);
                let archived = update.action.archived.unwrap_or(false);
                state.change(move |db| db::set_archived(db, &chat, archived)).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::PinUpdate(update) => {
            patch_flags(&state, &update.jid, update.action.pinned, None, None);
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::MuteUpdate(update) => {
            let until = update.action.mute_end_timestamp.and_then(mute_end);
            patch_flags(&state, &update.jid, None, update.action.muted.map(|muted| (muted, until)), None);
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::MarkChatAsReadUpdate(update) => {
            let unread = if update.action.read.unwrap_or(true) { 0 } else { 1 };
            patch_flags(&state, &update.jid, None, None, Some(unread));
            state.with(|state| {
                let chat = normalize(&state.aliases, &update.jid);
                db::drop_unsent_mark(&state.db, &chat).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        Event::IncomingCall(call) => match &call.action {
            CallAction::Offer { caller_pn, .. } => {
                let chat = state.with(|state| normalize(&state.aliases, caller_pn.as_ref().unwrap_or(&call.from)));
                calls.ring(call, chat);
            }
            CallAction::Terminate { call_id, .. } => calls.stop_ringing(call_id),
            _ => {}
        },
        Event::MissedCall(call) => calls.stop_ringing(&call.call_id),
        Event::CallEndedElsewhere(call) => calls.stop_ringing(&call.call_id),
        Event::UndecryptableMessage(missing) if missing.unavailable_type == UnavailableType::ViewOnce => {
            match state.with(|state| view_once_placeholder(state, &missing.info)) {
                Ok(Some(stored)) => {
                    inbound.send(Inbound::Messages(vec![stored])).await.ok();
                }
                Ok(None) => {}
                Err(error) => log::error!("could not save a view once message: {error}"),
            }
        }
        Event::StarUpdate(update) => {
            state.with(|state| {
                let chat = normalize(&state.aliases, &update.chat_jid);
                set_star(&state.db, &chat, &update.message_id, update.action.starred.unwrap_or(false)).ok();
            });
            inbound.send(Inbound::Reload).await.ok();
        }
        _ => {}
    }
}

// Like WhatsApp with read receipts off: read-self tells our own devices only, so the sender sees no blue ticks.
pub(super) async fn mark_read_quietly(client: &Client, chat: &Jid, ids: &[&str]) -> bool {
    let now = chrono::Utc::now().timestamp().to_string();
    for chunk in ids.chunks(256) {
        let Some((first, rest)) = chunk.split_first() else {
            continue;
        };
        let mut receipt = whatsapp_rust::NodeBuilder::new("receipt")
            .attr("to", chat)
            .attr("type", "read-self")
            .attr("id", *first)
            .attr("t", now.as_str());
        if !rest.is_empty() {
            let items: Vec<_> = rest.iter().map(|id| whatsapp_rust::NodeBuilder::new("item").attr("id", *id).build()).collect();
            receipt = receipt.children(vec![whatsapp_rust::NodeBuilder::new("list").children(items).build()]);
        }
        if let Err(error) = client.send_node(receipt.build()).await {
            log::error!("could not mark messages read on your other devices: {error}");
            return false;
        }
    }
    true
}

pub(super) fn view_once_placeholder(state: &mut State, info: &MessageInfo) -> rusqlite::Result<Option<StoredMessage>> {
    let source = &info.source;
    if skip_chat(&source.chat) {
        return Ok(None);
    }
    let chat = normalize(&state.aliases, &source.chat);
    let sender_jid = normalize(&state.aliases, &source.sender);
    let push_name = if source.is_from_me { String::new() } else { info.push_name.to_string() };
    if !push_name.is_empty() {
        db::save_name(&state.db, &sender_jid, &push_name, NameRank::PushName)?;
    }
    let ts = info.timestamp.as_secs();
    db::save_chat(
        &state.db,
        &ChatPatch {
            jid: chat.clone(),
            name: None,
            group: source.is_group,
            pinned: None,
            muted: None,
            unread: None,
            last_ts: Some(ts),
            archived: None,
            muted_until: None,
        },
    )?;
    if !source.is_from_me {
        state.count_unread(&chat)?;
    }
    let expires = db::expires_at(ts, db::chat_timer(&state.db, &chat));
    let stored = StoredMessage {
        chat,
        sender_name: push_name.clone(),
        keys: None,
        thumb: None,
        expires,
        message: Message {
            id: 0,
            wire_id: Some(info.id.to_string().into()),
            sender: if source.is_from_me {
                Sender::Me
            } else if push_name.is_empty() {
                Sender::Contact(phone_label(&sender_jid).into())
            } else {
                Sender::Contact(push_name.into())
            },
            sender_jid: Some(sender_jid.into()),
            sent_at: local_time(ts),
            text: SharedString::default(),
            media: Media::ViewOnce("View once message".into()),
            link: None,
            quote: None,
            delivery: if source.is_from_me { Delivery::Sent } else { Delivery::Read },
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

pub(super) fn patch_flags(
    state: &Shared,
    jid: &Jid,
    pinned: Option<bool>,
    muted: Option<(bool, Option<i64>)>,
    unread: Option<u32>,
) {
    state.with(|state| {
        let chat = normalize(&state.aliases, jid);
        let patch = ChatPatch {
            group: chat.ends_with("@g.us"),
            jid: chat,
            name: None,
            pinned,
            muted: muted.map(|(muted, _)| muted),
            unread,
            last_ts: None,
            archived: None,
            muted_until: muted.and_then(|(_, until)| until),
        };
        if let Some(count) = unread {
            state.marked(&patch.jid, count);
            db::save_chat(&state.db, &patch).ok();
        } else {
            state.change(move |db| db::save_chat(db, &patch)).ok();
        }
    });
}

pub(super) async fn name_group(client: &Arc<Client>, state: &Shared, group: &str) {
    let Ok(jid) = group.parse::<Jid>() else {
        return;
    };
    let Ok(meta) = client.groups().fetch_metadata(&jid).await else {
        return;
    };
    let Some(subject) = meta.subject.filter(|s| !s.is_empty()) else {
        return;
    };
    state.with(|state| {
        db::save_chat(
            &state.db,
            &ChatPatch {
                jid: group.to_string(),
                name: Some(subject),
                group: true,
                pinned: None,
                muted: None,
                unread: None,
                last_ts: None,
                archived: None,
                muted_until: None,
            },
        )
        .ok();
    });
}

pub(super) fn live_messages(state: &mut State, batch: &MessageBatch) -> rusqlite::Result<Live> {
    let mut live = Live::default();
    for inbound in batch.iter() {
        let info = &inbound.info;
        let source = &info.source;
        if skip_chat(&source.chat) {
            continue;
        }
        if let Some(alt) = &source.sender_alt {
            remember_alias(state, &source.sender, alt)?;
        }
        let chat = normalize(&state.aliases, &source.chat);
        let content = match parse(&inbound.message) {
            Parsed::Content(content) => content,
            Parsed::Edit { target, text } => {
                let (at, id, new) = (chat.clone(), target.clone(), text.clone());
                state.change(move |db| db::apply_edit(db, &at, &id, &new))?;
                live.changes.push(Change {
                    chat,
                    wire_id: target,
                    text: Some(text),
                    revoked: false,
                });
                continue;
            }
            Parsed::Revoke { target } => {
                let (at, id) = (chat.clone(), target.clone());
                let keep_deleted = crate::plus::current().keep_deleted;
                state.change(move |db| db::apply_revoke(db, &at, &id, keep_deleted))?;
                live.changes.push(Change {
                    chat,
                    wire_id: target,
                    text: None,
                    revoked: true,
                });
                continue;
            }
            Parsed::Reaction { target, emoji } => {
                let sender = if source.is_from_me {
                    "me".to_string()
                } else {
                    normalize(&state.aliases, &source.sender)
                };
                db::save_reaction(&state.db, &chat, &target, &sender, &emoji)?;
                live.threads.push(chat);
                continue;
            }
            Parsed::Timer { seconds } => {
                state.change(move |db| db::set_chat_timer(db, &chat, seconds))?;
                live.timer_changed = true;
                continue;
            }
            Parsed::PollVote { poll_id, payload, iv } => {
                live.votes.push(PendingVote {
                    chat,
                    poll_id,
                    voter: source.sender.to_non_ad(),
                    payload,
                    iv,
                });
                continue;
            }
            Parsed::Skip => continue,
            Parsed::Pin { target, seconds } => {
                let at = info.timestamp.as_secs();
                save_pin(&state.db, &chat, &PinChange::new(target, at, seconds))?;
                live.threads.push(chat);
                continue;
            }
        };
        let sender_jid = normalize(&state.aliases, &source.sender);
        let group = source.is_group;
        let push_name = info.push_name.to_string();
        if !source.is_from_me && !push_name.is_empty() {
            db::save_name(&state.db, &sender_jid, &push_name, NameRank::PushName)?;
        }
        let ts = info.timestamp.as_secs();
        let known: bool = state
            .db
            .query_row("SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1 AND last_ts > 0)", [&chat], |row| row.get(0))?;
        live.unknown_chat |= !known;
        if group && !state.named_groups.contains(&chat) {
            let named: bool = state
                .db
                .query_row("SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1 AND name != '')", [&chat], |row| row.get(0))?;
            if !named {
                live.new_groups.push(chat.clone());
            }
            state.named_groups.insert(chat.clone());
        }
        db::save_chat(
            &state.db,
            &ChatPatch {
                jid: chat.clone(),
                name: None,
                group,
                pinned: None,
                muted: None,
                unread: None,
                last_ts: Some(ts),
                archived: None,
                muted_until: None,
            },
        )?;
        if !source.is_from_me {
            state.count_unread(&chat)?;
        }
        if content.timer > 0 && db::chat_timer(&state.db, &chat) != content.timer {
            db::set_chat_timer(&state.db, &chat, content.timer)?;
            live.timer_changed = true;
        }
        let sender_name = if source.is_from_me { String::new() } else { push_name };
        if source.is_from_me
            && matches!(content.media, Media::Sticker)
            && let Some(keys) = &content.keys
        {
            let file = crate::stickers::StickerFile {
                sha: keys.sha.clone(),
                direct_path: keys.direct_path.clone(),
                media_key: keys.media_key.clone(),
                enc_sha: keys.enc.clone(),
                length: keys.len,
                mime: keys.mime.clone(),
                width: content.width,
                height: content.height,
            };
            crate::stickers::save_sticker(&state.db, &file, None)?;
            crate::stickers::mark_used(&state.db, &file.sha, crate::stickers::millis(ts))?;
        }
        if let Some(poll) = &content.poll {
            let creator = if source.is_from_me {
                state.me.clone()
            } else {
                sender_jid.clone()
            };
            db::save_poll(
                &state.db,
                &chat,
                info.id.as_str(),
                &db::StoredPoll {
                    question: poll.question.clone(),
                    options: poll.options.clone(),
                    selectable: poll.selectable,
                    secret: poll.secret.clone(),
                    creator,
                },
            )?;
        }
        let attachment = attachment_of(&content);
        let quote = content.quote.map(|(target, participant, text)| Quote {
            target: target.map(Into::into),
            sender: quote_sender(state, participant.as_deref()),
            text: text.into(),
        });
        let (text, mentions) = resolve_mentions(state, content.text, &content.mentions);
        live.stored.push(StoredMessage {
            chat,
            sender_name: sender_name.clone(),
            keys: content.keys,
            thumb: content.thumb,
            expires: db::expires_at(ts, content.timer),
            message: Message {
                id: 0,
                wire_id: Some(info.id.to_string().into()),
                sender: if source.is_from_me {
                    Sender::Me
                } else if sender_name.is_empty() {
                    Sender::Contact(phone_label(&sender_jid).into())
                } else {
                    Sender::Contact(sender_name.into())
                },
                sender_jid: Some(sender_jid.into()),
                sent_at: local_time(ts),
                text: text.into(),
                media: content.media,
                link: content.link,
                quote,
                delivery: if source.is_from_me { Delivery::Sent } else { Delivery::Read },
                attachment,
                edited: false,
                revoked: false,
                reactions: Vec::new(),
                mentions,
                starred: false,
            },
        });
    }
    db::save_messages(&mut state.db, &live.stored)?;
    Ok(live)
}

pub(super) async fn record_vote(client: &Arc<Client>, state: &Shared, vote: PendingVote) -> Option<String> {
    let (poll, vote) = state.with(|state| {
        let found = db::poll(&state.db, &vote.chat, &vote.poll_id);
        match found {
            Some(poll) => Some((poll, vote)),
            None => {
                // The poll may be in history that is not written yet, so the vote is tried again after it.
                if state.meanwhile.imports > 0 {
                    state.meanwhile.votes.push(vote);
                }
                None
            }
        }
    })?;
    let secret = poll.secret?;
    let creator = poll.creator.parse::<Jid>().ok()?;
    let hashes = client
        .polls()
        .decrypt_vote_raw(
            PollVoteCiphertext {
                enc_payload: &vote.payload,
                enc_iv: &vote.iv,
            },
            &secret,
            &vote.poll_id,
            &creator,
            &vote.voter,
        )
        .await
        .ok()?;
    state
        .with(|state| {
            let voter = normalize(&state.aliases, &vote.voter);
            let voter = if voter == state.me { "me".to_string() } else { voter };
            db::save_vote(&state.db, &vote.chat, &vote.poll_id, &voter, &hashes)
        })
        .ok()?;
    Some(vote.chat)
}

pub(super) fn attachment_of(content: &Content) -> Option<Attachment> {
    content.keys.as_ref().map(|_| Attachment {
        width: content.width,
        height: content.height,
        thumb: content.thumb.as_deref().and_then(thumbnail),
        path: None,
        transfer: Transfer::Idle,
    })
}

pub(super) fn quote_sender(state: &State, participant: Option<&str>) -> Sender {
    let Some(participant) = participant.filter(|p| !p.is_empty()) else {
        return Sender::Me;
    };
    let jid = participant
        .parse::<Jid>()
        .map(|jid| normalize(&state.aliases, &jid))
        .unwrap_or_else(|_| participant.to_string());
    let name: Option<String> = state
        .db
        .query_row("SELECT name FROM names WHERE jid = ?1", [&jid], |row| row.get(0))
        .ok();
    Sender::Contact(name.unwrap_or_else(|| phone_label(&jid)).into())
}

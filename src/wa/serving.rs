use super::*;

pub(super) async fn serve_commands(
    client: Arc<Client>,
    commands: Receiver<Command>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
    logged_out: Arc<std::sync::atomic::AtomicBool>,
    calls: Calls,
) {
    let downloads = Arc::new(tokio::sync::Semaphore::new(3));
    let mut avatars = tokio::task::JoinSet::new();
    let mut linking = tokio::task::JoinSet::new();
    while let Ok(command) = commands.recv().await {
        match command {
            Command::Send { chat, text, local, quote, mentions, link } => {
                let sent_at = chrono::Local::now().timestamp();
                let me = state.with(|state| state.me.clone());
                let local_quote = quote.as_ref().map(|quote| stored_quote(&state, quote, &me));
                let (wire, mentioned) = wire_text(&text, &mentions);
                let mut outgoing_message = reply_message(&wire, quote.as_ref(), &me, mentioned.clone());
                if let Some(link) = &link {
                    add_link_preview(&mut outgoing_message, &wire, link);
                }
                with_chat_timer(&state, &chat, &mut outgoing_message);
                let result = match chat.parse::<Jid>() {
                    Ok(jid) => client
                        .send_message(jid, outgoing_message)
                        .await
                        .map_err(|error| log::error!("send failed: {error}"))
                        .ok(),
                    Err(_) => None,
                };
                let wire_id = result.map(|sent| sent.message_id.to_string());
                if let Some(id) = &wire_id {
                    let mut message = outgoing(id, sent_at, text.into(), Media::None, None);
                    message.quote = local_quote;
                    message.link = link;
                    message.mentions = mentions
                        .iter()
                        .filter(|member| mentioned.contains(&member.jid.to_string()))
                        .map(|member| Mention {
                            name: member.name.clone(),
                            me: false,
                        })
                        .collect();
                    if let Err(error) = record_sent(&state, &chat, message, None, None, sent_at) {
                        inbound.send(Inbound::Error(format!("Message sent but could not be saved locally: {error}"))).await.ok();
                    }
                }
                inbound
                    .send(Inbound::SendResult { chat, local, wire_id, sent_at })
                    .await
                    .ok();
            }
            Command::SendFile { chat, path, voice, caption, quote, local } => {
                let me = state.with(|state| state.me.clone());
                let context = quote.as_ref().map(|quote| quote_context(quote, &me));
                let stored = quote.as_ref().map(|quote| stored_quote(&state, quote, &me));
                let outgoing_file =
                    OutgoingFile { path, name: None, voice, as_document: false, caption, context, quote: stored };
                deliver_file(&client, &state, &inbound, chat, outgoing_file, local).await;
            }
            Command::Forward { chat, from, wire_id, text, file, local } => {
                let Some(file) = file else {
                    let sent_at = chrono::Local::now().timestamp();
                    let mut extended = wa::message::ExtendedTextMessage::default();
                    extended.text = Some(text.clone());
                    extended.context_info = MessageField::some(forwarded_context());
                    let mut message = wa::Message::default();
                    message.extended_text_message = MessageField::some(extended);
                    with_chat_timer(&state, &chat, &mut message);
                    let result = match chat.parse::<Jid>() {
                        Ok(jid) => client
                            .send_message(jid, message)
                            .await
                            .map_err(|error| log::error!("forward failed: {error}"))
                            .ok(),
                        Err(_) => None,
                    };
                    let sent = result.map(|sent| sent.message_id.to_string());
                    if let Some(id) = &sent {
                        let message = outgoing(id, sent_at, text.into(), Media::None, None);
                        if let Err(error) = record_sent(&state, &chat, message, None, None, sent_at) {
                            inbound.send(Inbound::Error(format!("Message sent but could not be saved locally: {error}"))).await.ok();
                        }
                    }
                    inbound
                        .send(Inbound::SendResult { chat, local, wire_id: sent, sent_at })
                        .await
                        .ok();
                    continue;
                };
                let as_document = state
                    .with(|state| db::media_keys(&state.db, &from, &wire_id))
                    .is_some_and(|keys| keys.kind == "document");
                let path = match file.path {
                    Some(path) => Some(path),
                    None => {
                        let path = download(&client, &state, &from, &wire_id, file.name.as_deref()).await;
                        inbound
                            .send(Inbound::Downloaded { chat: from, wire_id, path: path.clone() })
                            .await
                            .ok();
                        path
                    }
                };
                let Some(path) = path else {
                    let sent_at = chrono::Local::now().timestamp();
                    inbound
                        .send(Inbound::SendResult { chat, local, wire_id: None, sent_at })
                        .await
                        .ok();
                    continue;
                };
                let outgoing_file = OutgoingFile {
                    path: path.clone(),
                    name: file.name,
                    voice: file.voice,
                    as_document,
                    caption: text,
                    context: Some(forwarded_context()),
                    quote: None,
                };
                if let Some(id) = deliver_file(&client, &state, &inbound, chat.clone(), outgoing_file, local).await {
                    inbound
                        .send(Inbound::Downloaded { chat, wire_id: id, path: Some(path) })
                        .await
                        .ok();
                }
            }
            Command::Download { chat, wire_id, name } => {
                let client = client.clone();
                let state = state.clone();
                let inbound = inbound.clone();
                let downloads = downloads.clone();
                tokio::spawn(async move {
                    let _permit = downloads.acquire().await.ok();
                    let path = download(&client, &state, &chat, &wire_id, name.as_deref()).await;
                    inbound
                        .send(Inbound::Downloaded { chat, wire_id, path })
                        .await
                        .ok();
                });
            }
            Command::MarkRead { chat, items } => {
                let Ok(jid) = chat.parse::<Jid>() else {
                    continue;
                };
                let mut by_sender: HashMap<Option<String>, Vec<String>> = HashMap::new();
                for (id, sender) in items {
                    by_sender.entry(sender).or_default().push(id);
                }
                for (sender, ids) in by_sender {
                    if !send_read_receipts(&client, &jid, sender.as_deref(), &ids).await {
                        let kept = store_locally(&state, |db| {
                            db::keep_unsent_receipts(db, &chat, sender.as_deref(), &ids)
                        });
                        if let Err(error) = kept {
                            log::error!("could not keep read receipts for later: {error}");
                        }
                    }
                }
                mark_chat(&client, &state, &chat, true).await;
            }
            Command::Pin { chat, pinned } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let actions = client.chat_actions();
                    let done = if pinned {
                        actions.pin_chat(&jid).await
                    } else {
                        actions.unpin_chat(&jid).await
                    };
                    if let Err(error) = done {
                        report(&inbound, format!("Could not change the pin on your other devices: {error}")).await;
                    }
                }
            }
            Command::Mute { chat, muted, until } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let actions = client.chat_actions();
                    let done = match until {
                        Some(end) if muted => actions.mute_chat_until(&jid, end * 1_000).await,
                        _ if muted => actions.mute_chat(&jid).await,
                        _ => actions.unmute_chat(&jid).await,
                    };
                    if let Err(error) = done {
                        report(&inbound, format!("Could not change mute on your other devices: {error}")).await;
                    }
                }
            }
            Command::React { chat, wire_id, emoji } => {
                if let Err(error) = react(&client, &state, &chat, &wire_id, &emoji).await {
                    report(&inbound, format!("Could not send your reaction: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Vote { chat, poll_id, options } => {
                if let Err(error) = vote(&client, &state, &chat, &poll_id, &options).await {
                    report(&inbound, format!("Could not send your vote: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Edit { chat, wire_id, text } => {
                let Ok(jid) = chat.parse::<Jid>() else {
                    continue;
                };
                let edited = match target_ref(&jid, &wire_id, None, true) {
                    Some(target) => client
                        .edit_message(EditRequest::new(target, wa::Message::text(text.clone())))
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    None => Err("this message cannot be edited".to_string()),
                };
                match edited {
                    Ok(()) => {
                        let at = chat.clone();
                        if let Err(error) = state.with(|state| state.change(move |db| db::apply_edit(db, &at, &wire_id, &text))) {
                            report(&inbound, format!("Message was edited but the local copy could not be updated: {error}")).await;
                        }
                    }
                    Err(error) => report(&inbound, format!("Could not edit the message: {error}")).await,
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Revoke { chat, wire_id } => {
                let Ok(jid) = chat.parse::<Jid>() else {
                    continue;
                };
                let revoked = match target_ref(&jid, &wire_id, None, true) {
                    Some(target) => client
                        .revoke_message(&target)
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    None => Err("this message cannot be deleted".to_string()),
                };
                match revoked {
                    Ok(()) => {
                        let at = chat.clone();
                        if let Err(error) = state.with(|state| state.change(move |db| db::apply_revoke(db, &at, &wire_id, false))) {
                            report(&inbound, format!("Message was deleted but the local copy could not be updated: {error}")).await;
                        }
                    }
                    Err(error) => report(&inbound, format!("Could not delete the message: {error}")).await,
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::Typing { chat, typing } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let chatstate = client.chatstate();
                    if typing {
                        chatstate.send_composing(&jid).await.ok();
                    } else {
                        chatstate.send_paused(&jid).await.ok();
                    }
                }
            }
            Command::Watch { chat } => {
                if let Ok(jid) = chat.parse::<Jid>()
                    && !jid.is_group()
                {
                    client.presence().subscribe(jid).await.ok();
                }
            }
            Command::FetchOlder { chat } => {
                let oldest = state.with(|state| db::oldest_message(&state.db, &chat));
                if let (Ok(jid), Some((id, from_me, ts))) = (chat.parse::<Jid>(), oldest) {
                    client
                        .fetch_message_history(&jid, &id, from_me, ts * 1000, 50)
                        .await
                        .map_err(|error| log::error!("could not ask the phone for older messages: {error}"))
                        .ok();
                }
            }
            Command::Archive { chat, archived } => {
                if let Ok(jid) = chat.parse::<Jid>() {
                    let actions = client.chat_actions();
                    let done = if archived {
                        actions.archive_chat(&jid, None).await
                    } else {
                        actions.unarchive_chat(&jid, None).await
                    };
                    if let Err(error) = done {
                        report(&inbound, format!("Could not change the archive on your other devices: {error}")).await;
                    }
                }
                if let Err(error) = state.with(|state| state.change(move |db| db::set_archived(db, &chat, archived))) {
                    report(&inbound, format!("Could not save the archive change: {error}")).await;
                }
            }
            Command::FetchMembers { chat } => {
                let client = client.clone();
                let state = state.clone();
                let inbound = inbound.clone();
                tokio::spawn(async move {
                    if let Some(members) = fetch_members(&client, &state, &chat).await {
                        inbound.send(Inbound::Members { chat, members }).await.ok();
                    }
                });
            }
            Command::Recipients { chat, wire_id } => {
                receipts::gather(chat, wire_id, &client, &state, &inbound);
            }
            Command::FetchAvatars => {
                let client = client.clone();
                let state = state.clone();
                let inbound = inbound.clone();
                avatars.abort_all();
                avatars.spawn(async move { fetch_avatars(&client, &state, &inbound).await });
            }
            Command::Logout => {
                logged_out.store(true, std::sync::atomic::Ordering::SeqCst);
                let outcome = client.logout().await;
                log::warn!("unlinked: {outcome:?}");
                if let Err(error) = state.with(State::erase) {
                    report(&inbound, format!("Could not remove your local messages: {error}")).await;
                }
                inbound.send(Inbound::LoggedOut).await.ok();
            }
            Command::Presence { hidden } => {
                if hidden {
                    client.set_presence_policy(PresencePolicy::Manual);
                } else {
                    client.set_presence_policy(PresencePolicy::Automatic);
                }
                announce_presence(&client, hidden).await;
            }
            Command::MarkUnread { chat } => mark_chat(&client, &state, &chat, false).await,
            Command::RetryReads => retry_reads(&client, &state).await,
            Command::LinkWithPhone { number } => {
                linking.abort_all();
                linking.spawn(request_link_code(client.clone(), number, inbound.clone()));
            }
            Command::CancelPhoneLink => {
                linking.abort_all();
                client.cancel_pair_code().await;
                client.reconnect_immediately().await;
            }
            Command::StartCall { chat, microphone } => calls.dial(chat, microphone),
            Command::AcceptCall { call_id, microphone } => calls.accept(&call_id, microphone),
            Command::RejectCall { call_id } => calls.reject(&call_id),
            Command::EndCall => calls.hang_up(),
            Command::SetCallMuted(muted) => calls.set_muted(muted),
            Command::SendStatus { text, recipients } => {
                let posted = post_status(&client, &text, &recipients).await;
                inbound.send(Inbound::StatusPosted(posted)).await.ok();
            }
            Command::Star { chat, wire_id, starred } => {
                if let Err(error) = marked::star(&client, &state, &chat, &wire_id, starred).await {
                    report(&inbound, format!("Could not change the star: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::PinMessage { chat, wire_id, pinned_for } => {
                if let Err(error) = marked::pin(&client, &state, &chat, &wire_id, pinned_for).await {
                    report(&inbound, format!("Could not change the pinned message: {error}")).await;
                }
                inbound.send(Inbound::Thread(chat)).await.ok();
            }
            Command::ChatMenu(request) => chat_menu::run(request, &client, &state, &inbound).await,
            Command::Info(request) => info::run(request, &client, &state, &inbound).await,
            Command::Sticker(request) => stickers::run(request, &client, &state, &inbound).await,
            Command::Profile(request) => profile::run(request, &client, &state, &inbound),
            Command::Remove(removal) => removal::run(removal, &client, &state, &inbound).await,
            Command::SaveContact { jid, name } => {
                if let Err(error) = save_contact(&client, &state, &jid, &name).await {
                    report(&inbound, format!("Could not save the contact: {error}")).await;
                }
                inbound.send(Inbound::Reload).await.ok();
            }
            Command::SendCard { chat, media, local } => {
                let sent_at = chrono::Local::now().timestamp();
                let wire_id = send_card(&client, &state, &inbound, &chat, media, sent_at).await;
                inbound
                    .send(Inbound::SendResult { chat, local, wire_id, sent_at })
                    .await
                    .ok();
            }
        }
    }
}

pub(super) async fn send_read_receipts(client: &Arc<Client>, chat: &Jid, sender: Option<&str>, ids: &[String]) -> bool {
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    if crate::plus::current().hide_read {
        return chat.is_group() || mark_read_quietly(client, chat, &refs).await;
    }
    let sender = sender.and_then(|sender| sender.parse::<Jid>().ok());
    client
        .mark_as_read(chat, sender.as_ref(), &refs)
        .await
        .map_err(|error| log::error!("could not send read receipts: {error}"))
        .is_ok()
}

pub(super) async fn mark_chat(client: &Arc<Client>, state: &Shared, chat: &str, read: bool) {
    let Ok(jid) = chat.parse::<Jid>() else {
        return;
    };
    let sent = client.chat_actions().mark_chat_as_read(&jid, read, None).await;
    if let Err(error) = &sent {
        log::error!("could not mark a chat on your other devices: {error}");
    }
    let kept = store_locally(state, |db| match &sent {
        Ok(_) => db::drop_unsent_mark(db, chat),
        Err(_) => db::keep_unsent_mark(db, chat, read),
    });
    if let Err(error) = kept {
        log::error!("could not keep a read change for later: {error}");
    }
    state.with(|state| state.marked(chat, u32::from(!read)));
}

pub(super) async fn retry_reads(client: &Arc<Client>, state: &Shared) {
    let (receipts, marks) = state.with(|state| {
        let receipts = db::unsent_receipts(&state.db).unwrap_or_default();
        (receipts, db::unsent_marks(&state.db).unwrap_or_default())
    });
    for unsent in receipts {
        let Ok(jid) = unsent.chat.parse::<Jid>() else {
            continue;
        };
        if send_read_receipts(client, &jid, unsent.sender.as_deref(), &unsent.ids).await {
            let dropped = store_locally(state, |db| db::drop_unsent_receipts(db, &unsent.chat, &unsent.ids));
            if let Err(error) = dropped {
                log::error!("could not forget sent read receipts: {error}");
            }
        }
    }
    for (chat, read) in marks {
        mark_chat(client, state, &chat, read).await;
    }
}

pub(super) async fn announce_presence(client: &Arc<Client>, hidden: bool) {
    let presence = client.presence();
    let sent = if hidden {
        presence.set_unavailable().await
    } else {
        presence.set_available().await
    };
    if let Err(error) = sent {
        log::error!("could not set your online status, it is set again after a reconnect: {error}");
    }
}

pub(super) async fn request_link_code(client: Arc<Client>, number: String, inbound: ChannelSender<Inbound>) {
    if let Err(error) = client.wait_for_socket_ready(SOCKET_TIMEOUT).await {
        log::error!("could not get a linking code: {error}");
        inbound.send(Inbound::LinkCodeFailed(link_code_problem(None).to_string())).await.ok();
        return;
    }
    // A code that is still valid would make the new request fail.
    client.cancel_pair_code().await;
    let options = PairCodeOptions {
        phone_number: number,
        ..Default::default()
    };
    // Both the code and a failure arrive as events.
    client.pair_with_code(options).await.ok();
}

pub(super) async fn save_contact(client: &Arc<Client>, state: &Shared, jid: &str, name: &str) -> Result<(), String> {
    let id = jid.parse::<Jid>().map_err(|error| error.to_string())?;
    let first = name.split_whitespace().next().map(str::to_string);
    client
        .chat_actions()
        .save_contact(&id, Some(name.to_string()), first, true)
        .await
        .map_err(|error| error.to_string())?;
    store_locally(state, |db| db::save_contact_name(db, jid, name))
}

pub(super) async fn post_status(client: &Arc<Client>, text: &str, recipients: &[String]) -> Result<usize, String> {
    let people: Vec<Jid> = recipients.iter().filter_map(|jid| jid.parse().ok()).collect();
    if people.is_empty() {
        return Err("choose at least one person".to_string());
    }
    if !client.is_logged_in() {
        return Err("Kwebbol is not connected to WhatsApp, try again in a moment".to_string());
    }
    client
        .status()
        .send_text(
            text,
            STATUS_BACKGROUND,
            FontType::SYSTEM,
            &people,
            StatusSendOptions::default().with_privacy(StatusPrivacySetting::AllowList),
        )
        .await
        .map(|_| people.len())
        .map_err(|error| error.to_string())
}

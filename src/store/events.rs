use super::*;

impl Store {
    pub(super) fn apply_all(&mut self, events: Vec<Inbound>, cx: &mut Context<Self>) {
        let mut touched = Touched::default();
        for event in events {
            let next = self.touched_by(&event);
            touched.thread |= next.thread;
            touched.list |= next.list;
            self.apply(event, cx);
        }
        self.touch(touched, cx);
    }

    pub(super) fn touched_by(&self, event: &Inbound) -> Touched {
        let in_chat = |chat: &str| Touched {
            thread: self.current.as_deref() == Some(chat),
            list: true,
        };
        match event {
            Inbound::Connecting
            | Inbound::Online
            | Inbound::Syncing(_)
            | Inbound::Synced
            | Inbound::Stopped(_)
            | Inbound::Me(_) => Touched::LIST,
            Inbound::Presence { .. }
            | Inbound::LinkCode { .. }
            | Inbound::LinkCodeFailed(_)
            | Inbound::Reload
            | Inbound::History
            | Inbound::Thread(_)
            | Inbound::Error(_)
            | Inbound::Trouble(_)
            | Inbound::Call(_)
            | Inbound::Members { .. }
            | Inbound::MembersChanged(_)
            | Inbound::Info(_)
            | Inbound::Profile(_)
            | Inbound::Recipients { .. }
            | Inbound::Stickers
            | Inbound::StatusPosted(_) => Touched::NEITHER,
            Inbound::Avatar { chat, .. }
            | Inbound::Receipt { chat, .. }
            | Inbound::Typing { chat, .. }
            | Inbound::SendResult { chat, .. } => in_chat(chat),
            Inbound::FileSent { chat, .. } | Inbound::Downloaded { chat, .. } => Touched {
                list: false,
                ..in_chat(chat)
            },
            Inbound::Qr(_)
            | Inbound::Linked
            | Inbound::LoggedOut
            | Inbound::Messages(_)
            | Inbound::Changed(_)
            | Inbound::Removed { .. }
            | Inbound::Restore(_)
            | Inbound::ChatMenu(_) => Touched::EVERYTHING,
        }
    }

    pub(super) fn apply(&mut self, event: Inbound, cx: &mut Context<Self>) {
        match event {
            Inbound::Qr(code) => {
                self.linked = false;
                self.qr = Some(code.into());
            }
            Inbound::Linked => {
                self.linked = true;
                self.qr = None;
                self.set_code_link(CodeLink::Idle);
            }
            Inbound::LinkCode { code, valid_for } => self.show_link_code(code, valid_for, cx),
            Inbound::LinkCodeFailed(problem) => self.fail_link_code(problem),
            Inbound::Connecting => {
                self.link = Link::Connecting;
                if !self.linked && matches!(self.code_link, CodeLink::Shown(_)) {
                    self.fail_link_code("The connection dropped, so that code no longer works. Get a new one.");
                }
            }
            Inbound::Online => {
                self.link = Link::Online;
                if let Some(trouble) = self.trouble.take()
                    && self.error.as_ref() == Some(&trouble)
                {
                    self.error = None;
                }
                self.bridge.send(Command::FetchAvatars);
                self.refresh_people();
                if let Some(id) = &self.current {
                    self.bridge.send(Command::Watch { chat: id.to_string() });
                }
            }
            Inbound::Presence { chat, text } => {
                if let Some(chat) = self.chat_mut(&chat) {
                    chat.presence = text.map(SharedString::from);
                }
            }
            Inbound::Avatar { chat, path } => {
                if let Some(chat) = self.chat_mut(&chat) {
                    chat.avatar = path.map(Into::into);
                }
            }
            Inbound::Members { chat, members } => {
                self.members.insert(chat.into(), members);
            }
            Inbound::MembersChanged(chat) => {
                self.follow_members(&chat);
                if self.members.contains_key(chat.as_str())
                    || self.current.as_deref() == Some(chat.as_str())
                {
                    self.bridge.send(Command::FetchMembers { chat });
                }
            }
            Inbound::LoggedOut => {
                self.members.clear();
                self.linked = false;
                self.qr = None;
                self.set_code_link(CodeLink::Idle);
                self.chats.clear();
                self.positions.clear();
                self.contacts.clear();
                self.searches.clear();
                self.contacts_revision = self.contacts_revision.wrapping_add(1);
                self.current = None;
                self.drafts.clear();
                self.call = None;
                self.status_post = StatusPost::Draft;
                self.sync.finish();
                self.history_requested.clear();
                self.history_exhausted.clear();
                self.newer_exhausted.clear();
                self.pins.clear();
                self.menu = Default::default();
                self.info = Default::default();
                self.receipts = Default::default();
                self.stickers = Default::default();
                self.profile = Default::default();
                self.me = SharedString::default();
                self.thread_revision = self.thread_revision.wrapping_add(1);
            }
            Inbound::Syncing(progress) => {
                let turn = self.sync.update(progress);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SYNC_SILENT_FOR).await;
                    this.update(cx, |store, cx| {
                        store.sync.give_up(turn);
                        store.touch(Touched::LIST, cx);
                    })
                    .ok();
                })
                .detach();
            }
            Inbound::Synced => {
                self.sync.finish();
                self.bridge.send(Command::RetryReads);
                self.reload_stickers(cx);
            }
            Inbound::Me(name) => self.me = name.into(),
            Inbound::Messages(messages) => {
                let used_sticker = messages
                    .iter()
                    .any(|stored| stored.message.sender.is_me() && matches!(stored.message.media, Media::Sticker));
                if used_sticker {
                    self.reload_stickers(cx);
                }
                self.receive(messages, cx)
            }
            Inbound::FileSent {
                chat,
                local,
                media,
                video,
            } => {
                if let Some(chat_state) = self.chat_mut(&chat)
                    && let Some(message) = chat_state.messages.iter_mut().find(|m| m.id == local)
                {
                    message.media = media;
                    if let (Some(attachment), Some(video)) = (message.attachment.as_mut(), video) {
                        attachment.width = video.width;
                        attachment.height = video.height;
                        attachment.thumb = crate::model::thumbnail(&video.frame);
                    }
                }
            }
            Inbound::SendResult {
                chat,
                local,
                wire_id,
                sent_at,
            } => {
                let mut changed = false;
                if let Some(chat_state) = self.chat_mut(&chat)
                    && let Some(message) = chat_state.messages.iter_mut().find(|m| m.id == local)
                {
                    message.sent_at = local_time(sent_at);
                    changed = true;
                    match wire_id {
                        Some(id) => {
                            message.wire_id = Some(id.into());
                            message.delivery = message.delivery.max_with(Delivery::Sent);
                        }
                        None => message.delivery = Delivery::Failed,
                    }
                }
                if changed && self.current.as_deref() == Some(chat.as_str()) {
                    self.thread_revision = self.thread_revision.wrapping_add(1);
                }
            }
            Inbound::Receipt { chat, ids, delivery } => {
                self.follow_receipts(&chat, &ids, cx);
                if let Some(chat) = self.chat_mut(&chat) {
                    let matches = |m: &Message| {
                        m.sender.is_me()
                            && m.wire_id.as_ref().is_some_and(|w| ids.iter().any(|id| id == w.as_ref()))
                    };
                    for message in chat.messages.iter_mut().filter(|m| matches(m)) {
                        message.delivery = message.delivery.max_with(delivery);
                    }
                    if let Some(preview) = chat.preview.as_mut().filter(|m| matches(m)) {
                        preview.delivery = preview.delivery.max_with(delivery);
                    }
                }
            }
            Inbound::Typing { chat, typing } => {
                let changed = self.chat(&chat).is_some_and(|chat| chat.typing != typing);
                if let Some(chat) = self.chat_mut(&chat) {
                    chat.typing = typing;
                }
                if changed && self.current.as_deref() == Some(chat.as_str()) {
                    self.thread_revision = self.thread_revision.wrapping_add(1);
                }
            }
            Inbound::Removed {
                chat,
                wire_ids,
                gone,
            } => {
                self.forget_removed(&chat, &wire_ids, gone);
                self.schedule_reload(false, cx);
            }
            Inbound::Restore(chat) => self.restore_removed(&chat, cx),
            Inbound::Reload => self.schedule_reload(false, cx),
            Inbound::History => {
                self.schedule_reload(true, cx);
                self.reload_stickers(cx);
            }
            Inbound::Error(message) => self.error = Some(message.into()),
            Inbound::Stopped(reason) => {
                self.stopped = Some(reason.into());
                self.fail_link_code("Kwebbol is not connected to WhatsApp. Connect first, then get a code.");
            }
            Inbound::Trouble(message) => {
                let message: SharedString = message.into();
                self.trouble = Some(message.clone());
                self.error = self.trouble.clone();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(TROUBLE_LINGERS).await;
                    this.update(cx, |store, cx| store.expire_trouble(&message, cx)).ok();
                })
                .detach();
            }
            Inbound::Call(update) => self.apply_call(update, cx),
            Inbound::StatusPosted(posted) => {
                self.status_post = match posted {
                    Ok(people) => StatusPost::Posted(people),
                    Err(error) => StatusPost::Failed(error.into()),
                };
            }
            Inbound::Thread(chat) => {
                if self.chat(&chat).is_some_and(|c| c.loaded) {
                    self.refresh_thread(&chat, cx);
                }
            }
            Inbound::Changed(changes) => {
                let keep_deleted = self.settings.keep_deleted;
                for change in changes {
                    if let Some(chat) = self.chat_mut(&change.chat) {
                        let targets = chat
                            .messages
                            .iter_mut()
                            .chain(chat.preview.as_mut())
                            .filter(|m| m.wire_id.as_deref() == Some(change.wire_id.as_str()));
                        for message in targets {
                            if change.revoked && keep_deleted && !message.sender.is_me() {
                                message.revoked = true;
                            } else if change.revoked {
                                message.revoked = true;
                                message.text = SharedString::default();
                                message.media = Media::None;
                                message.attachment = None;
                                message.link = None;
                                message.quote = None;
                            } else if let Some(text) = &change.text {
                                message.edited = true;
                                message.text = text.clone().into();
                                message.link.take_if(|link| !text.contains(&*link.domain));
                            }
                        }
                    }
                    if change.revoked {
                        self.forget_pin(&change.chat, &change.wire_id);
                    } else if self.pins.contains_key(change.chat.as_str()) {
                        self.load_pins(&change.chat, cx);
                    }
                }
            }
            Inbound::Downloaded { chat, wire_id, path } => {
                let after = self.after_download.remove(wire_id.as_str());
                let mut finished = None;
                if let Some(chat) = self.chat_mut(&chat)
                    && let Some(message) = chat
                        .messages
                        .iter_mut()
                        .find(|m| m.wire_id.as_deref() == Some(wire_id.as_str()))
                    && let Some(attachment) = message.attachment.as_mut()
                {
                    match path {
                        Some(path) => {
                            let path = SharedString::from(path);
                            attachment.path = Some(path.clone());
                            attachment.transfer = Transfer::Idle;
                            finished = Some((message.id, path));
                        }
                        None => attachment.transfer = Transfer::Failed,
                    }
                }
                if let (Some((message, path)), Some(after)) = (finished, after) {
                    self.finish(message, after, path, cx);
                }
            }
            Inbound::ChatMenu(answer) => self.apply_menu(answer),
            Inbound::Info(answer) => self.apply_info(answer),
            Inbound::Stickers => self.reload_stickers(cx),
            Inbound::Recipients { chat, wire_id, failed } => {
                self.apply_recipients(&chat, &wire_id, failed, cx)
            }
            Inbound::Profile(answer) => self.apply_profile(answer),
        }
    }

    pub(super) fn receive(&mut self, messages: Vec<StoredMessage>, cx: &mut Context<Self>) {
        self.end_mutes();
        let current = self.current.clone();
        let mut read_now = Vec::new();
        let mut notices = Vec::new();
        let mut current_thread_changed = false;
        let fresh_after = chrono::Local::now().timestamp() - NOTIFY_WITHIN_SECONDS;
        for stored in messages {
            self.next_id += 1;
            self.newer_exhausted.remove(stored.chat.as_str());
            let mut message = stored.message;
            message.id = self.next_id;
            let is_current = current.as_deref() == Some(stored.chat.as_str());
            let Some(chat) = self.chat_mut(&stored.chat) else {
                self.schedule_reload(false, cx);
                continue;
            };
            if chat.typing && is_current {
                current_thread_changed = true;
            }
            chat.typing = false;
            let last_loaded_wire = chat.messages.iter().rev().find_map(|item| item.wire_id.as_ref());
            let tail_loaded = chat
                .preview
                .as_ref()
                .and_then(|preview| preview.wire_id.as_ref())
                .is_none_or(|preview_wire| Some(preview_wire) == last_loaded_wire);
            let duplicate = message.wire_id.as_ref().is_some_and(|wire| {
                chat.messages
                    .iter()
                    .rev()
                    .take(80)
                    .any(|m| m.wire_id.as_ref() == Some(wire))
            });
            if duplicate {
                continue;
            }
            let from_someone =
                !message.sender.is_me() && !matches!(message.media, Media::Notice(_));
            if from_someone {
                if is_current {
                    read_now.push(stored.chat.clone());
                }
                chat.unread += 1;
            }
            if from_someone
                && !chat.muted
                && crate::model::unix_seconds(message.sent_at) >= fresh_after
            {
                let title = if chat.group {
                    format!("{} · {}", message.sender.label(), chat.name)
                } else {
                    chat.name.to_string()
                };
                let body = message_preview(&message).unwrap_or_default();
                notices.push(Notice {
                    chat: chat.id.clone(),
                    title,
                    body,
                    avatar: chat.avatar.as_ref().map(|path| path.to_string()),
                });
            }
            chat.preview = Some(message.clone());
            if chat.loaded && tail_loaded {
                chat.messages.push(message);
                current_thread_changed |= is_current;
            }
        }
        read_now.dedup();
        for chat in read_now {
            self.mark_read(&chat);
        }
        if let Some(id) = current {
            self.auto_download(&id, cx);
        }
        if current_thread_changed {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        if !notices.is_empty() {
            cx.emit(StoreEvent::Incoming(notices));
        }
    }

    pub(super) fn schedule_reload(&mut self, history_response: bool, cx: &mut Context<Self>) {
        self.pending_history_response |= history_response;
        if self.reload_pending {
            return;
        }
        self.reload_pending = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RELOAD_AFTER).await;
            this.update(cx, |store, cx| {
                store.reload_pending = false;
                let history_response = std::mem::take(&mut store.pending_history_response);
                store.reload(history_response, cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn reload(&mut self, history_response: bool, cx: &mut Context<Self>) {
        if self.db.is_none() {
            return;
        }
        self.reload_generation = self.reload_generation.wrapping_add(1);
        let generation = self.reload_generation;
        let path = self.db_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| Ok((db::load_chats(db)?, db::load_contacts(db)?)))
                })
                .await;
            this.update(cx, |store, cx| {
                if store.reload_generation == generation {
                    store.apply_reload(result, history_response, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn apply_reload(
        &mut self,
        result: Result<(Vec<Chat>, Vec<(String, String, i64)>), String>,
        history_response: bool,
        cx: &mut Context<Self>,
    ) {
        let history_chats: HashSet<ChatId> = if history_response {
            self.history_requested.drain().collect()
        } else {
            Default::default()
        };
        let (chats, contacts) = match result {
            Ok(result) => result,
            Err(error) => {
                log::error!("could not reload the chat list: {error}");
                return;
            }
        };
        let first_chats = self.chats.is_empty();
        let mut previous: HashMap<ChatId, Chat> = std::mem::replace(&mut self.chats, chats)
            .into_iter()
            .map(|chat| (chat.id.clone(), chat))
            .collect();
        for chat in &mut self.chats {
            if let Some(old) = previous.remove(&chat.id) {
                chat.loaded = old.loaded && self.current.as_ref() == Some(&chat.id);
                chat.typing = old.typing;
                chat.presence = old.presence;
                chat.messages = old.messages;
            }
        }
        self.index_chats();
        if self.contacts != contacts {
            self.contacts = contacts;
            self.contacts_revision = self.contacts_revision.wrapping_add(1);
        }
        let previous_current = self.current.clone();
        if let Some(id) = self.current.clone()
            && self.chat(&id).is_none()
            && let Some(chat) = previous.remove(&id)
        {
            self.chats.push(chat);
            self.index_chats();
        }
        if self.current.is_none() && first_chats {
            self.current = self.visible(Filter::All, "").first().cloned();
        }
        if self.current != previous_current {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        if let Some(id) = self.current.clone() {
            let was_loaded = self.chat(&id).is_some_and(|chat| chat.loaded);
            if history_chats.contains(&id) {
                self.load_older_page(id.clone(), true, cx);
            } else if was_loaded {
                self.refresh_thread(&id, cx);
            } else {
                self.load_thread(&id, cx);
            }
            self.mark_read(&id);
        }
        let current = self.current.clone();
        for id in history_chats.into_iter().filter(|id| current.as_ref() != Some(id)) {
            self.load_older_page(id, true, cx);
        }
        self.changed(cx);
    }
}

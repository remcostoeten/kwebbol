use super::*;

impl Store {
    pub(super) fn assign_ids(&mut self, messages: &mut [Message]) {
        for message in messages {
            self.next_id += 1;
            message.id = self.next_id;
        }
    }

    pub(super) fn load_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.db.is_none() || self.chat(id).is_none() {
            return;
        }
        let id = id.to_string();
        let query_id = id.clone();
        let path = self.db_path.clone();
        let generation = self.next_thread_generation(&id);
        self.loading_threads.insert(id.clone().into());
        self.load_pins(&id, cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread(db, &query_id, db::FIRST_PAGE))
                })
                .await;
            this.update(cx, |store, cx| store.apply_thread_load(id, generation, result, cx)).ok();
        })
        .detach();
    }

    /**
     * @name prefetch
     * @description Loads the newest messages of a chat that is likely to be opened next.
     *
     * @example
     * store.prefetch("31612345678@s.whatsapp.net", cx);
     */
    pub fn prefetch(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.loading_threads.contains(id) && self.chat(id).is_some_and(|chat| !chat.loaded) {
            self.load_thread(id, cx);
        }
    }

    pub(super) fn next_thread_generation(&mut self, id: &str) -> u64 {
        let generation = self.thread_generations.entry(id.into()).or_default();
        *generation = generation.wrapping_add(1);
        *generation
    }

    pub(super) fn next_refresh_generation(&mut self, id: &str) -> u64 {
        let generation = self.refresh_generations.entry(id.into()).or_default();
        *generation = generation.wrapping_add(1);
        *generation
    }

    pub(super) fn apply_thread_load(
        &mut self,
        id: String,
        generation: u64,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.thread_generations.get(id.as_str()) != Some(&generation) {
            return;
        }
        self.loading_threads.remove(id.as_str());
        let mut messages = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not load chat history: {error}");
                return;
            }
        };
        self.assign_ids(&mut messages);
        if let Some(chat) = self.chat(&id) {
            let newest = messages.last().map(|message| message.sent_at);
            let mut shown: HashMap<&WireId, &Message> = chat
                .messages
                .iter()
                .filter_map(|message| Some((message.wire_id.as_ref()?, message)))
                .collect();
            for message in &mut messages {
                if let Some(old) = message.wire_id.as_ref().and_then(|wire| shown.remove(wire)) {
                    message.id = old.id;
                    keep_transfer(message, old);
                }
            }
            messages.extend(
                chat.messages
                    .iter()
                    .filter(|message| match &message.wire_id {
                        None => true,
                        Some(wire) => shown.contains_key(wire) && Some(message.sent_at) >= newest,
                    })
                    .cloned(),
            );
        }
        if let Some(chat) = self.chat_mut(&id) {
            chat.messages = messages;
            chat.loaded = true;
        }
        if let Some(count) = self.pending_receipts.remove(id.as_str()) {
            self.send_receipts(&id, count);
        }
        self.newer_exhausted.remove(id.as_str());
        if self.current.as_deref() != Some(id.as_str()) {
            return;
        }
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.auto_download(&id, cx);
        self.changed(cx);
    }

    /**
     * @name seek_message
     * @description Loads a bounded conversation page around a stored message.
     *
     * @example
     * store.seek_message("wire-id".into(), cx);
     */
    pub fn seek_message(&mut self, wire_id: String, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.db.is_none() {
            return;
        }
        let path = self.db_path.clone();
        let query_id = id.to_string();
        let generation = self.next_thread_generation(&id);
        self.loading_threads.remove(&id);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread_around(db, &query_id, &wire_id, 40, 40))
                })
                .await;
            this.update(cx, |store, cx| store.apply_seek(id, generation, result, cx)).ok();
        })
        .detach();
    }

    pub(super) fn apply_seek(
        &mut self,
        id: ChatId,
        generation: u64,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.thread_generations.get(id.as_str()) != Some(&generation) {
            return;
        }
        let mut messages = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not jump to the selected message: {error}");
                return;
            }
        };
        if messages.is_empty() {
            return;
        }
        if let Some(chat) = self.chat(&id) {
            messages.extend(chat.messages.iter().filter(|message| message.wire_id.is_none()).cloned());
        }
        self.assign_ids(&mut messages);
        if let Some(chat) = self.chat_mut(&id) {
            chat.messages = messages;
            chat.loaded = true;
        }
        self.newer_exhausted.remove(&id);
        if self.current.as_ref() == Some(&id) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.auto_download(&id, cx);
        self.changed(cx);
    }

    pub(super) fn refresh_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.chat(id).filter(|chat| chat.loaded) else {
            self.load_thread(id, cx);
            return;
        };
        let wire_ids: Vec<String> = chat
            .messages
            .iter()
            .filter_map(|message| message.wire_id.as_ref().map(ToString::to_string))
            .collect();
        self.load_pins(id, cx);
        if wire_ids.is_empty() {
            return;
        }
        let id = id.to_string();
        let path = self.db_path.clone();
        let query_id = id.clone();
        let generation = self.next_refresh_generation(&id);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_messages(db, &query_id, &wire_ids))
                })
                .await;
            this.update(cx, |store, cx| store.apply_thread_refresh(id, generation, result, cx)).ok();
        })
        .detach();
    }

    pub(super) fn apply_thread_refresh(
        &mut self,
        id: String,
        generation: u64,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.refresh_generations.get(id.as_str()) != Some(&generation) {
            return;
        }
        let refreshed = match result {
            Ok(messages) => messages
                .into_iter()
                .filter_map(|message| {
                    let wire = message.wire_id.as_ref()?.to_string();
                    Some((wire, message))
                })
                .collect::<HashMap<_, _>>(),
            Err(error) => {
                log::error!("could not refresh the open chat: {error}");
                return;
            }
        };
        if let Some(chat) = self.chat_mut(&id) {
            for message in &mut chat.messages {
                let Some(wire) = message.wire_id.as_ref() else {
                    continue;
                };
                if let Some(mut updated) = refreshed.get(wire.as_ref()).cloned() {
                    updated.id = message.id;
                    keep_transfer(&mut updated, message);
                    *message = updated;
                }
            }
        }
        self.changed(cx);
    }

    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.db.is_none()
            || self.loading_older.contains(&id)
            || self.history_requested.contains(&id)
            || !self.history_requested.is_empty()
            || self.history_exhausted.contains(&id)
        {
            return;
        }
        self.load_older_page(id, false, cx);
    }

    pub(super) fn load_older_page(&mut self, id: ChatId, server_response: bool, cx: &mut Context<Self>) {
        let Some(anchor) = self
            .chat(&id)
            .and_then(|chat| chat.messages.iter().find_map(|message| message.wire_id.as_ref()))
            .map(ToString::to_string)
        else {
            return;
        };
        self.loading_older.insert(id.clone());
        let path = self.db_path.clone();
        let query_id = id.to_string();
        let query_anchor = anchor.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread_before(db, &query_id, &query_anchor, db::THREAD_LIMIT))
                })
                .await;
            this.update(cx, |store, cx| store.apply_older(id, anchor, result, server_response, cx)).ok();
        })
        .detach();
    }

    pub(super) fn apply_older(
        &mut self,
        id: ChatId,
        anchor: String,
        result: Result<Vec<Message>, String>,
        server_response: bool,
        cx: &mut Context<Self>,
    ) {
        self.loading_older.remove(&id);
        let mut older = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not load older messages: {error}");
                return;
            }
        };
        if older.is_empty() {
            // The phone needs a real message to count back from. A chat of only group lines has none.
            let anchored = self.chat(&id).is_some_and(|chat| {
                chat.messages
                    .iter()
                    .any(|message| message.wire_id.is_some() && !matches!(message.media, Media::Notice(_)))
            });
            if server_response || !anchored {
                self.history_exhausted.insert(id);
            } else if self.history_requested.insert(id.clone()) {
                self.bridge.send(Command::FetchOlder { chat: id.to_string() });
            }
            return;
        }
        self.history_requested.remove(&id);
        self.assign_ids(&mut older);
        let Some(chat) = self.chat_mut(&id) else {
            return;
        };
        let current_anchor = chat.messages.iter().find_map(|message| message.wire_id.as_ref());
        if current_anchor.is_none_or(|wire| wire.as_ref() != anchor) {
            return;
        }
        older.append(&mut chat.messages);
        chat.messages = older;
        if self.current.as_ref() == Some(&id) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.changed(cx);
    }

    /**
     * @name load_newer
     * @description Loads the next stored page after the visible chat messages.
     *
     * @example
     * store.load_newer(cx);
     */
    pub fn load_newer(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else {
            return;
        };
        if self.db.is_none() || self.loading_newer.contains(&id) || self.newer_exhausted.contains(&id) {
            return;
        }
        let Some(anchor) = self
            .chat(&id)
            .and_then(|chat| chat.messages.iter().rev().find_map(|message| message.wire_id.as_ref()))
            .map(ToString::to_string)
        else {
            return;
        };
        self.loading_newer.insert(id.clone());
        let path = self.db_path.clone();
        let query_id = id.to_string();
        let query_anchor = anchor.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    db::read(&path, |db| db::load_thread_after(db, &query_id, &query_anchor, db::THREAD_LIMIT))
                })
                .await;
            this.update(cx, |store, cx| store.apply_newer(id, anchor, result, cx)).ok();
        })
        .detach();
    }

    pub(super) fn apply_newer(
        &mut self,
        id: ChatId,
        anchor: String,
        result: Result<Vec<Message>, String>,
        cx: &mut Context<Self>,
    ) {
        self.loading_newer.remove(&id);
        let mut newer = match result {
            Ok(messages) => messages,
            Err(error) => {
                log::error!("could not load newer messages: {error}");
                return;
            }
        };
        if newer.is_empty() {
            self.newer_exhausted.insert(id);
            return;
        }
        self.assign_ids(&mut newer);
        let Some(chat) = self.chat_mut(&id) else {
            return;
        };
        let current_anchor = chat.messages.iter().rev().find_map(|message| message.wire_id.as_ref());
        if current_anchor.is_none_or(|wire| wire.as_ref() != anchor) {
            return;
        }
        let mut pending = Vec::new();
        chat.messages.retain(|message| {
            if message.wire_id.is_none() {
                pending.push(message.clone());
                false
            } else {
                true
            }
        });
        chat.messages.append(&mut newer);
        chat.messages.append(&mut pending);
        if self.current.as_ref() == Some(&id) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.changed(cx);
    }
}

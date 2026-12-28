use super::*;

pub(super) fn name_list(completion: &Completion, cx: &mut Context<Conversation>) -> AnyElement {
    let row = |ix: usize, label: SharedString, cx: &mut Context<Conversation>| {
        let selected = ix == completion.selected;
        div()
            .id(("emoji-name", ix))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(selected)
            .h(px(32.))
            .px(px(10.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .when(selected, |el| el.bg(themed_rgb(FOCUS)))
            .when(!selected, |el| el.hover(|style| style.bg(themed_rgb(MENU_HOVER))))
            .on_click(cx.listener(move |this, _, window, cx| this.pick_name(Some(ix), window, cx)))
    };
    let (label, rows): (&str, Vec<AnyElement>) = match &completion.choices {
        Choices::Emoji(matches) => (
            "Emoji names",
            matches
                .iter()
                .enumerate()
                .map(|(ix, emoji)| {
                    row(ix, emoji.label.into(), cx)
                        .child(div().flex_none().font_family(EMOJI_FONT).text_size(text_px(17.)).child(emoji.glyph))
                        .child(div().flex_1().min_w(px(0.)).truncate().child(emoji.label))
                        .child(
                            div()
                                .max_w(px(130.))
                                .truncate()
                                .text_size(text_px(12.))
                                .text_color(themed_rgb(tertiary()))
                                .child(format!(":{}:", emoji.name())),
                        )
                        .into_any_element()
                })
                .collect(),
        ),
        Choices::Members(members) => (
            "Group members",
            members
                .iter()
                .enumerate()
                .map(|(ix, member)| {
                    row(ix, format!("Mention {}", member.name).into(), cx)
                        .child(div().flex_1().min_w(px(0.)).truncate().child(member.name.clone()))
                        .into_any_element()
                })
                .collect(),
        ),
    };
    deferred(
        div()
            .id("emoji-names")
            .role(Role::ListBox)
            .aria_label(label)
            .absolute()
            .bottom(relative(1.))
            .left(px(0.))
            .mb(px(8.))
            .w(px(340.))
            .occlude()
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .p(px(4.))
            .rounded(px(10.))
            .bg(themed_rgb(MENU))
            .border_1()
            .border_color(themed_rgb(MENU_LINE))
            .children(rows),
    )
    .with_priority(1)
    .into_any_element()
}

impl Conversation {
    pub(super) fn on_typing(&mut self, cx: &mut Context<Self>) {
        let empty = self.composer.read(cx).value().trim().is_empty();
        if empty {
            if self.typing_since.take().is_some() {
                self.store.update(cx, |store, _| store.set_typing(false));
            }
            return;
        }
        let stale = self
            .typing_since
            .is_none_or(|since| since.elapsed() > TYPING_REFRESH);
        if stale {
            self.typing_since = Some(Instant::now());
            self.store.update(cx, |store, _| store.set_typing(true));
            self.typing_idle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TYPING_IDLE).await;
                this.update(cx, |this, cx| {
                    if this.typing_since.take().is_some() {
                        this.store.update(cx, |store, _| store.set_typing(false));
                    }
                })
                .ok();
            }));
        }
    }

    pub fn toggle_stickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_id.is_none() || self.recorder.is_some() {
            return;
        }
        self.toggle_menu(Menu::Stickers, cx);
        if self.menu != Some(Menu::Stickers) {
            self.focus_composer(window, cx);
            return;
        }
        let store = self.store.clone();
        let picker = cx.new(|cx| StickerPicker::new(store, window, cx));
        let events = cx.subscribe_in(&picker, window, |this, picker, event: &StickerEvent, window, cx| match event {
            StickerEvent::Picked(path) => {
                let path = path.clone();
                let reply = match &this.compose {
                    Some(Compose::Reply { id, .. }) => Some(*id),
                    _ => None,
                };
                if reply.is_some() {
                    this.compose = None;
                }
                this.store.update(cx, |store, cx| store.send_sticker(path, reply, cx));
                this.show_newest(cx);
                this.close_menu(cx);
                this.focus_composer(window, cx);
            }
            StickerEvent::Closed => {
                // A click into another field closes the picker too, and the cursor belongs there then.
                let focused = picker.read(cx).is_focused(window, cx);
                this.close_menu(cx);
                if focused {
                    this.focus_composer(window, cx);
                }
            }
        });
        self.sticker_picker = Some((picker, events));
    }

    pub fn toggle_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_id.is_none() || self.recorder.is_some() {
            return;
        }
        self.toggle_menu(Menu::Emoji, cx);
        if self.menu != Some(Menu::Emoji) {
            self.focus_composer(window, cx);
            return;
        }
        self.open_picker(None, window, cx);
    }

    pub(super) fn react_with_any(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_id.is_none() || self.recorder.is_some() {
            return;
        }
        self.react_menu = None;
        self.menu = Some(Menu::Emoji);
        self.menu_closed = None;
        self.open_picker(Some(id), window, cx);
        cx.notify();
    }

    pub(super) fn open_picker(&mut self, reacting: Option<MessageId>, window: &mut Window, cx: &mut Context<Self>) {
        let recent = self.store.read(cx).settings().recent_emoji.clone();
        let picker = cx.new(|cx| EmojiPicker::new(recent, window, cx));
        let events = cx.subscribe_in(&picker, window, |this, picker, event, window, cx| match event {
            PickerEvent::Picked(glyph) => match this.reacting {
                Some(id) => {
                    let glyph = *glyph;
                    this.remember_emoji(glyph, cx);
                    this.store.update(cx, |store, cx| store.react(id, glyph, cx));
                    this.close_menu(cx);
                    this.focus_composer(window, cx);
                }
                None => this.insert_emoji(*glyph, window, cx),
            },
            PickerEvent::Closed => {
                let focused = picker.read(cx).is_focused(window, cx);
                this.close_menu(cx);
                if focused {
                    this.focus_composer(window, cx);
                }
            }
        });
        self.picker = Some((picker, events));
        self.reacting = reacting;
    }

    pub(super) fn set_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let text = draft.text().to_string();
        self.draft = draft;
        self.completion = None;
        self.dismissed_name = None;
        self.mentioned.clear();
        self.composer
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.follow_link(cx);
    }

    pub fn follow_link(&mut self, cx: &mut Context<Self>) {
        let wanted = !self.is_editing()
            && self.pending_files().is_empty()
            && self.store.read(cx).settings().link_previews;
        let text = if wanted { self.composer.read(cx).value() } else { SharedString::default() };
        let chat = self.chat_id.clone();
        self.link_preview.update(cx, |preview, cx| preview.follow(chat, &text, cx));
    }

    pub fn remove_link_preview(&mut self, cx: &mut Context<Self>) -> bool {
        self.recorder.is_none() && self.link_preview.update(cx, |preview, cx| preview.remove(cx))
    }

    pub(super) fn on_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let composer = self.composer.read(cx);
            (composer.value(), composer.cursor())
        };
        let replacement = match self.draft.update(&text, cursor) {
            Some(typed) if typed.is_whitespace() && self.store.read(cx).settings().convert_smileys => {
                self.draft.smiley_before(cursor)
            }
            Some(':') => self.draft.name_before(cursor),
            _ => None,
        };
        if let Some(Replacement { range, glyph }) = replacement {
            self.completion = None;
            self.replace_text(range, glyph, cursor, window, cx);
            return;
        }
        let in_group = self.store.read(cx).current().is_some_and(|chat| chat.group);
        if let Some((range, query)) = mention_query(&text, cursor).filter(|_| in_group) {
            if self.dismissed_name == Some(range.start) {
                return;
            }
            let members: Vec<Member> = search_members(self.store.read(cx).members(), query, NAME_MATCHES)
                .into_iter()
                .cloned()
                .collect();
            self.completion = (!members.is_empty()).then_some(Completion {
                range,
                choices: Choices::Members(members),
                selected: 0,
            });
            return;
        }
        let Some(token) = self.draft.token(cursor) else {
            self.completion = None;
            self.dismissed_name = None;
            return;
        };
        if self.dismissed_name == Some(token.range.start) {
            return;
        }
        let matches = emoji::search(&token.query, NAME_MATCHES);
        self.completion = (!matches.is_empty()).then_some(Completion {
            range: token.range,
            choices: Choices::Emoji(matches),
            selected: 0,
        });
    }

    pub(super) fn replace_text(
        &mut self,
        range: Range<usize>,
        glyph: &str,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = range.start + glyph.len() + cursor.saturating_sub(range.end);
        self.composer.update(cx, |state, cx| {
            let text = state.value();
            let start = text[..range.start].encode_utf16().count();
            let end = start + text[range].encode_utf16().count();
            state.replace_text_in_range(Some(start..end), glyph, window, cx);
            state.set_selected_range(cursor..cursor, cx);
        });
    }

    pub(super) fn follow_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(completion) = &self.completion else {
            return;
        };
        let cursor = self.composer.read(cx).cursor();
        if cursor <= completion.range.start || cursor > completion.range.end {
            self.completion = None;
            self.redraw_composer(cx);
        }
    }

    pub(super) fn step_name(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(completion) = &mut self.completion else {
            return;
        };
        let count = completion.choices.len();
        completion.selected = (completion.selected + if down { 1 } else { count - 1 }) % count;
        cx.stop_propagation();
        self.redraw_composer(cx);
    }

    pub(super) fn pick_name(&mut self, ix: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(completion) = self.completion.take() else {
            return;
        };
        cx.stop_propagation();
        let ix = ix.unwrap_or(completion.selected);
        let cursor = completion.range.end;
        match completion.choices {
            Choices::Emoji(matches) => {
                if let Some(picked) = matches.get(ix) {
                    self.replace_text(completion.range, picked.glyph, cursor, window, cx);
                    self.remember_emoji(picked.glyph, cx);
                }
            }
            Choices::Members(members) => {
                if let Some(picked) = members.into_iter().nth(ix) {
                    let insert = format!("@{} ", picked.name);
                    self.replace_text(completion.range, &insert, cursor, window, cx);
                    if !self.mentioned.iter().any(|member| member.jid == picked.jid) {
                        self.mentioned.push(picked);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn dismiss_names(&mut self, cx: &mut Context<Self>) {
        if let Some(completion) = self.completion.take() {
            self.dismissed_name = Some(completion.range.start);
            cx.stop_propagation();
            self.redraw_composer(cx);
        }
    }

    pub(super) fn remember_emoji(&mut self, glyph: &'static str, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            if store.settings().recent_emoji.first().is_none_or(|recent| recent != glyph) {
                store.update_settings(|settings| settings.remember_emoji(glyph), cx);
            }
        });
    }

    pub(super) fn ready(&self, cx: &App) -> bool {
        let has_text = !self.composer.read(cx).value().trim().is_empty();
        self.chat_id.is_some() && (has_text || (!self.is_editing() && !self.pending_files().is_empty()))
    }

    pub(super) fn is_editing(&self) -> bool {
        matches!(self.compose, Some(Compose::Edit { .. }))
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (mut text, cursor) = {
            let composer = self.composer.read(cx);
            (composer.value(), composer.cursor())
        };
        if self.store.read(cx).settings().convert_smileys {
            self.draft.update(&text, cursor);
            text = self.draft.convert().into();
        }
        self.store.update(cx, |store, _| store.set_typing(false));
        self.typing_since = None;
        let files = match &self.chat_id {
            Some(chat) if !self.is_editing() => self.pending.remove(chat).unwrap_or_default(),
            _ => Vec::new(),
        };
        let reply = match self.compose.take() {
            Some(Compose::Edit { id }) => {
                self.store.update(cx, |store, cx| store.edit(id, text, cx));
                self.finish_send(window, cx);
                return;
            }
            Some(Compose::Reply { id, .. }) => Some(id),
            None => None,
        };
        let sent = if files.is_empty() {
            let mentions = std::mem::take(&mut self.mentioned);
            let link = self.link_preview.update(cx, |preview, _| preview.take(&text));
            self.store.update(cx, |store, cx| store.send(text, reply, mentions, link, cx))
        } else {
            self.send_files(files, text, reply, cx);
            true
        };
        if sent {
            self.finish_send(window, cx);
        }
    }

    pub(super) fn finish_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_draft(Draft::default(), window, cx);
        self.keep_draft(cx);
        self.list.scroll_to_end();
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(super) fn insert_emoji(&mut self, emoji: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |state, cx| state.insert(emoji, window, cx));
        self.remember_emoji(emoji, cx);
        self.close_menu(cx);
        self.focus_composer(window, cx);
    }

    pub(super) fn start_reply(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let found = self
            .store
            .read(cx)
            .current()
            .and_then(|chat| chat.messages.iter().find(|m| m.id == id))
            .map(|m| {
                let text = if m.text.is_empty() {
                    m.media.summary().unwrap_or_default()
                } else {
                    m.text.clone()
                };
                (m.sender.label(), text)
            });
        if let Some((label, text)) = found {
            self.compose = Some(Compose::Reply { id, label, text });
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub(super) fn start_edit(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .store
            .read(cx)
            .current()
            .and_then(|chat| chat.messages.iter().find(|m| m.id == id))
            .map(|m| m.text.clone());
        if let Some(text) = text {
            self.compose = Some(Compose::Edit { id });
            self.set_draft(Draft::literal(&text), window, cx);
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub fn cancel_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mode) = self.compose.take() else {
            return false;
        };
        if matches!(mode, Compose::Edit { .. }) {
            self.set_draft(Draft::default(), window, cx);
            self.keep_draft(cx);
        }
        cx.notify();
        true
    }

    pub(super) fn render_compose_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, body): (SharedString, SharedString) = match self.compose.as_ref()? {
            Compose::Reply { label, text, .. } => (format!("Replying to {label}").into(), text.clone()),
            Compose::Edit { .. } => ("Editing message".into(), "Press Enter to save, Escape to cancel.".into()),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mb(px(6.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(themed_rgb(BAND))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(div().text_size(text_px(12.5)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().truncate().text_size(text_px(12.5)).text_color(themed_rgb(SECONDARY)).child(body)),
                )
                .child(icon_button("compose-cancel", "close", 15., false).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.cancel_compose(window, cx);
                    },
                )))
                .into_any_element(),
        )
    }

    pub(super) fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((recorder, _)) = &self.recorder {
            return div().flex_none().pb(px(12.)).child(column().child(recorder.clone()));
        }
        let ready = self.ready(cx);
        let field = div()
            .py(px(6.5))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step_name(true, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step_name(false, cx)))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| this.dismiss_names(cx)))
            .capture_action(cx.listener(|this, _: &Paste, window, cx| this.paste_files(window, cx)))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.pick_name(None, window, cx)))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if !action.shift && !action.secondary {
                    this.pick_name(None, window, cx);
                }
            }))
            .child(
                Textarea::new(&self.composer)
                    .appearance(false)
                    .text_size(text_px(14.))
                    .line_height(text_px(21.)),
            );

        let send_label = if ready { "Send message" } else { "Record a voice note" };
        let send_button = pressable(div().id("send"), Role::Button, send_label)
            .size(px(34.))
            .flex_none()
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(ready, |el| {
                el.bg(themed_rgb(ACCENT))
                    .hover(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                    .focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
            })
            .when(!ready, |el| el.hover(|style| style.bg(themed_rgb(ICON_HOVER))))
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_menu(cx);
                if this.ready(cx) {
                    this.send(window, cx);
                } else {
                    this.start_recording(window, cx);
                }
            }))
            .child(if ready {
                icon("send", 19., ON_ACCENT)
            } else {
                icon("mic", 19., SECONDARY)
            });

        div().flex_none().pb(px(12.)).child(
            column()
                .relative()
                .children(self.render_blocked(cx))
                .children(self.render_compose_bar(cx))
                .children(self.render_pending(cx))
                .child(self.link_preview.clone())
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_end()
                        .gap(px(12.))
                        .pl(px(16.))
                        .pr(px(8.))
                        .py(px(7.))
                        .rounded(px(10.))
                        .bg(themed_rgb(BAND))
                        .children(self.picker.as_ref().map(|(picker, _)| deferred(picker.clone()).with_priority(1)))
                        .children(
                            self.sticker_picker
                                .as_ref()
                                .map(|(picker, _)| deferred(picker.clone()).with_priority(1)),
                        )
                        .children(self.completion.as_ref().map(|completion| name_list(completion, cx)))
                        .when(self.menu == Some(Menu::Attach), |el| {
                            el.child(deferred(self.attach_menu.clone()).with_priority(1))
                        })
                        .child(
                            icon_button("attach", "plus", 19., self.menu == Some(Menu::Attach))
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_attach(window, cx))),
                        )
                        .child(div().flex_1().min_w(px(0.)).child(field))
                        .child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .child(
                                    icon_button("emoji", "emoji", 19., self.menu == Some(Menu::Emoji) && self.reacting.is_none())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_emoji(window, cx)
                                        })),
                                )
                                .child(
                                    icon_button("stickers", "sticker", 19., self.menu == Some(Menu::Stickers))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_stickers(window, cx)
                                        })),
                                )
                                .child(send_button),
                        ),
                ),
        )
    }
}

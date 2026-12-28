use super::*;

pub(super) fn notice_line(message: &Message) -> Stateful<Div> {
    let line = message.media.summary().unwrap_or_default();
    div()
        .id(SharedString::from(format!("message-{}", message.id)))
        .role(Role::ListItem)
        .aria_label(line.clone())
        .max_w(px(BUBBLE_MAX))
        .px(px(10.))
        .py(px(3.))
        .text_center()
        .text_size(text_px(11.5))
        .line_height(text_px(17.))
        .text_color(themed_rgb(tertiary()))
        .child(line)
}

pub(super) fn day_separator(date: NaiveDate) -> impl IntoElement {
    let label = match (today() - date).num_days() {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        2..=6 => date.format("%A").to_string(),
        _ => format!("{} {} {}", date.format("%A"), date.day(), date.format("%B %Y")),
    };
    div().flex().justify_center().child(
        div()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(8.))
            .bg(themed_rgb(BUBBLE_IN))
            .text_size(text_px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(themed_rgb(SECONDARY))
            .child(label),
    )
}

pub(super) fn media_card(glyph: &str, name: SharedString, meta: SharedString, nest: u32) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .pl(px(8.))
        .pr(px(16.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(themed_rgb(nest))
        .child(
            div()
                .size(px(36.))
                .rounded(px(7.))
                .bg(themed_rgb(FILE_ICON))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, 18., SECONDARY)),
        )
        .child(
            div()
                .child(div().text_size(text_px(13.)).font_weight(FontWeight::SEMIBOLD).child(name))
                .when(!meta.is_empty(), |el| {
                    el.child(div().text_size(text_px(11.5)).text_color(themed_rgb(tertiary())).child(meta))
                }),
        )
}

pub(super) fn photo_size(attachment: Option<&Attachment>, sticker: bool) -> (f32, f32) {
    if sticker {
        return (140., 140.);
    }
    let (w, h) = attachment
        .filter(|a| a.width > 0 && a.height > 0)
        .map(|a| (a.width as f32, a.height as f32))
        .unwrap_or((4., 3.));
    let scale = (PHOTO_MAX_W / w).min(PHOTO_MAX_H / h);
    ((w * scale).max(120.), (h * scale).max(90.))
}

impl Conversation {
    pub(super) fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let row = match self.rows.get(ix).copied() {
            Some(ThreadRow::Day(date)) => column()
                .pt(px(if ix == 0 { 20. } else { 14. }))
                .pb(px(10.))
                .child(day_separator(date))
                .into_any_element(),
            Some(ThreadRow::Turn { start, end, .. }) => {
                let ids: Vec<MessageId> = self
                    .store
                    .read(cx)
                    .current()
                    .map(|chat| chat.messages.iter().take(end).skip(start).map(|m| m.id).collect())
                    .unwrap_or_default();
                for id in ids {
                    self.message_focus
                        .entry(id)
                        .or_insert_with(|| cx.focus_handle().tab_stop(true).tab_index(0));
                }
                let store = self.store.read(cx);
                let Some(chat) = store.current() else {
                    return div().into_any_element();
                };
                let group = chat.group;
                let len = chat.messages.len();
                let messages = chat.messages[start.min(len)..end.min(len)].to_vec();
                let last = ix + 1 == self.rows.len();
                column()
                    .pb(px(if last { 18. } else { 8. }))
                    .child(self.render_turn(messages, group, window, cx))
                    .into_any_element()
            }
            Some(ThreadRow::Typing) => column()
                .pb(px(18.))
                .child(
                    div().flex().child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(BUBBLE_RADIUS))
                            .bg(themed_rgb(BUBBLE_IN))
                            .text_color(themed_rgb(tertiary()))
                            .child("typing…"),
                    ),
                )
                .into_any_element(),
            None => div().into_any_element(),
        };
        div().w_full().child(row).into_any_element()
    }

    pub(super) fn render_turn(&self, messages: Vec<Message>, group: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(first) = messages.first() else {
            return div().into_any_element();
        };
        if matches!(first.media, Media::Notice(_)) {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .children(messages.iter().map(notice_line))
                .into_any_element();
        }
        let out = first.sender.is_me();
        let with_avatar = group && !out;
        let label = first.sender.label();
        let tint_key = first
            .sender_jid
            .clone()
            .unwrap_or_else(|| label.clone());
        let count = messages.len();
        let mut bubbles = Vec::with_capacity(count);
        for (ix, message) in messages.into_iter().enumerate() {
            let position = Position {
                first: ix == 0,
                last: ix + 1 == count,
                out,
                show_name: with_avatar && ix == 0,
            };
            bubbles.push(self.render_message(message, position, window, cx).into_any_element());
        }
        div()
            .flex()
            .items_end()
            .gap(px(8.))
            .when(out, |el| el.justify_end())
            .when(with_avatar, |el| {
                el.child(
                    div()
                        .flex_none()
                        .mb(px(2.))
                        .child(avatar(crate::model::initials(&label), crate::model::tint_for(&tint_key), 28.)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .min_w(px(0.))
                    .flex_1()
                    .when(out, |el| el.items_end())
                    .when(!out, |el| el.items_start())
                    .children(bubbles),
            )
            .into_any_element()
    }

    pub(super) fn render_message(&self, message: Message, position: Position, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let out = position.out;
        let id = message.id;
        let hidden = message.revoked && !self.revealed.contains(&id);
        let kept = message.revoked && (!message.text.is_empty() || !matches!(message.media, Media::None));
        let fill = if out { BUBBLE_OUT } else { BUBBLE_IN };
        let nest = if out { NEST_OUT } else { NEST_IN };
        let query = if self.find_open {
            self.find.read(cx).value().trim().to_string()
        } else {
            String::new()
        };
        let current_match = self.matches.get(self.match_ix).is_some_and(|wire_id| {
            message.wire_id.as_ref().is_some_and(|wire| wire.as_ref() == wire_id)
        });
        let flashing = self.flash == Some(id);
        let sticker = matches!(message.media, Media::Sticker) && !hidden;
        let visual = matches!(message.media, Media::Photo | Media::Video { .. })
            && message.attachment.is_some()
            && !hidden;
        let inset = if visual { 8. } else { 0. };
        let failed = message.delivery == Delivery::Failed && out;

        let meta = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .ml_auto()
            .pl(px(10.))
            .text_size(text_px(11.))
            .line_height(text_px(16.))
            .text_color(themed_rgb(tertiary()))
            .when(message.revoked && !hidden, |el| el.child("Deleted"))
            .when(message.edited, |el| el.child("Edited"))
            .when(message.starred && !message.revoked, |el| el.child(icon("star-filled", 11., tertiary())))
            .child(message.sent_at.format("%H:%M").to_string())
            .when(out, |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("status-{id}")))
                        .flex()
                        .items_center()
                        .when(failed, |el| {
                            pressable(el, Role::Button, "Not sent, try again")
                                .cursor_pointer()
                                .rounded(px(4.))
                                .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
                                .tooltip(|window, cx| Tooltip::new("Not sent. Click to try again.").build(window, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.store.update(cx, |store, cx| store.retry(id, cx));
                                }))
                        })
                        .child(tick(message.delivery)),
                )
            });

        let mut body = div().flex().flex_col().gap(px(5.)).min_w(px(0.));
        if position.show_name {
            body = body.child(
                div()
                    .px(px(inset))
                    .pt(px(if visual { 4. } else { 0. }))
                    .text_size(text_px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(match &message.sender {
                        Sender::Contact(name) => member_color(name),
                        Sender::Me => themed_rgb(PRIMARY),
                    })
                    .child(message.sender.label()),
            );
        }
        if let Some(quote) = message.quote.clone().filter(|_| !hidden) {
            let name_color = match &quote.sender {
                Sender::Me => themed_rgb(PRIMARY),
                Sender::Contact(name) => member_color(name),
            };
            let card = div()
                .id(SharedString::from(format!("quote-{id}")))
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(9.))
                .bg(themed_rgb(nest))
                .text_size(text_px(12.5))
                .line_height(text_px(17.))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(name_color).child(quote.sender.label()))
                .child(div().truncate().text_color(themed_rgb(SECONDARY)).child(quote.text));
            body = body.child(match quote.target {
                Some(target) => pressable(card, Role::Button, format!("Show the quoted message from {}", quote.sender.label()))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target.clone(), cx)))
                    .into_any_element(),
                None => card.into_any_element(),
            });
        }
        if !matches!(message.media, Media::None | Media::Unsupported) && !hidden {
            body = body.child(self.render_media(&message, nest, window, cx));
        }
        let Formatted { text: shown, marks } = if hidden {
            Formatted::default()
        } else {
            formatting::format(&message.text)
        };
        let links = find_links(&shown);
        if let Some(link) = message.link.clone().filter(|_| !hidden) {
            let target: Option<SharedString> = links
                .first()
                .map(|range| shown[range.clone()].to_string().into())
                .or_else(|| (!link.domain.is_empty()).then(|| format!("https://{}", link.domain).into()));
            let card = div()
                .id(SharedString::from(format!("preview-{id}")))
                .w_full()
                .rounded(px(9.))
                .bg(themed_rgb(nest))
                .px(px(10.))
                .py(px(8.))
                .text_size(text_px(12.5))
                .line_height(text_px(17.))
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(link.title.clone()))
                .when(!link.description.is_empty(), |el| {
                    el.child(div().truncate().text_color(themed_rgb(SECONDARY)).child(link.description))
                })
                .when(!link.domain.is_empty(), |el| {
                    el.child(div().text_size(text_px(11.5)).text_color(themed_rgb(tertiary())).child(link.domain))
                });
            body = body.child(match target {
                Some(target) => pressable(card, Role::Link, format!("Open {}", link.title))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let target = target.clone();
                        this.store.update(cx, |store, cx| store.open_outside(target, cx));
                    }))
                    .into_any_element(),
                None => card.into_any_element(),
            });
        }
        let text: Option<AnyElement> = if hidden {
            Some(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.))
                    .child(div().text_color(themed_rgb(tertiary())).child("This message was deleted"))
                    .when(kept, |el| {
                        el.child(
                            text_button(SharedString::from(format!("show-deleted-{id}")), "Show deleted message", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.revealed.insert(id);
                                    this.redraw_thread(cx);
                                })),
                        )
                    })
                    .into_any_element(),
            )
        } else if !message.text.is_empty() {
            let ranges = if query.is_empty() { Vec::new() } else { find_ranges(&shown, &query) };
            let chosen = self.link_choice.filter(|(message, _)| *message == id).map(|(_, ix)| ix);
            let mono = Theme::global(cx).mono_font_family.clone();
            let code: Vec<(Range<usize>, SharedString)> = marks
                .iter()
                .filter(|(_, mark)| *mark == Mark::Code)
                .map(|(range, _)| (range.clone(), mono.clone()))
                .collect();
            let mentions = mention_ranges(&shown, &message.mentions);
            let highlights = text_highlights(&links, &ranges, &marks, &mentions, chosen, current_match);
            let urls: Vec<SharedString> = links.iter().map(|range| shown[range.clone()].to_string().into()).collect();
            let styled = StyledText::new(shown)
                .with_highlights(highlights)
                .with_font_family_overrides(code);
            Some(if links.is_empty() {
                styled.into_any_element()
            } else {
                self.render_links(id, links.clone(), urls, chosen, styled, cx).into_any_element()
            })
        } else if matches!(message.media, Media::Unsupported) {
            let line = message.media.summary().unwrap_or_default();
            Some(div().text_color(themed_rgb(tertiary())).child(line).into_any_element())
        } else {
            None
        };
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .justify_end()
                .px(px(inset))
                .pb(px(if visual { 3. } else { 0. }))
                .text_size(text_px(14.))
                .line_height(text_px(20.))
                .when_some(text, |el, text| el.child(div().min_w(px(0.)).child(text)))
                .child(meta),
        );

        let small = px(BUBBLE_TIGHT);
        let large = px(BUBBLE_RADIUS);
        let (near_top, near_bottom) = (
            if position.first { large } else { small },
            if position.last { large } else { small },
        );
        let bubble = div()
            .max_w(px(BUBBLE_MAX))
            .min_w(px(0.))
            .when(!sticker && !visual, |el| el.px(px(12.)).py(px(7.)))
            .when(visual, |el| el.p(px(4.)))
            .when(!sticker, |el| el.bg(themed_rgb(if flashing { FOCUS } else { fill })))
            .when(sticker && flashing, |el| el.bg(themed_rgb(FOCUS)))
            .when(out, |el| {
                el.rounded_tl(large)
                    .rounded_bl(large)
                    .rounded_tr(near_top)
                    .rounded_br(near_bottom)
            })
            .when(!out, |el| {
                el.rounded_tr(large)
                    .rounded_br(large)
                    .rounded_tl(near_top)
                    .rounded_bl(near_bottom)
            })
            .child(body);

        let group = SharedString::from(format!("msg-{id}"));
        let has_actions = !message.revoked && (message.wire_id.is_some() || !message.text.is_empty());
        let picker_open = self.react_menu == Some(id);
        let set = ActionSet::of(&message);
        let active = picker_open
            || self.hovered == Some(id)
            || self.focused_message == Some(id)
            || self.confirm_delete == Some(id)
            || self.copied == Some(id)
            || self.pin_menu == Some(id);
        let actions = has_actions.then(|| {
            if active {
                self.hover_actions(&message, set, group.clone(), picker_open || self.pin_menu == Some(id), cx).into_any_element()
            } else {
                div().flex_none().w(px(set.width())).h(px(ACTION_SIZE)).into_any_element()
            }
        });
        let focus = self.message_focus.get(&id).cloned();
        let summary = if message.revoked {
            SharedString::from("This message was deleted")
        } else if message.text.is_empty() {
            message.media.summary().unwrap_or_default()
        } else {
            message.text.clone()
        };
        let mut line: Vec<AnyElement> = Vec::with_capacity(2);
        line.push(bubble.into_any_element());
        if let Some(actions) = actions {
            if out {
                line.insert(0, actions);
            } else {
                line.push(actions);
            }
        }
        let reactions = (!message.reactions.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .mt(px(-4.))
                .px(px(6.))
                .children(message.reactions.iter().map(|reaction| {
                    let emoji = reaction.emoji.clone();
                    pressable(
                        div().id(SharedString::from(format!("reaction-{id}-{emoji}"))),
                        Role::Button,
                        format!("{emoji}, {}", reaction.count),
                    )
                        .aria_toggled(if reaction.mine { Toggled::True } else { Toggled::False })
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .bg(themed_rgb(if reaction.mine { FOCUS } else { NEST_IN }))
                        .border_1()
                        .border_color(themed_rgb(SHEET))
                        .cursor_pointer()
                        .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                        .text_size(text_px(12.5))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.react(id, &emoji, cx));
                        }))
                        .child(div().font_family(EMOJI_FONT).child(reaction.emoji.clone()))
                        .when(reaction.count > 1, |el| {
                            el.child(div().text_color(themed_rgb(SECONDARY)).child(reaction.count.to_string()))
                        })
                }))
        });

        div()
            .id(SharedString::from(format!("message-{id}")))
            .group(group)
            .role(Role::ListItem)
            .aria_label(if message.starred && !message.revoked {
                format!("{}: {summary}, starred", message.sender.label())
            } else {
                format!("{}: {summary}", message.sender.label())
            })
            .when_some(focus, |el, focus| el.track_focus(&focus))
            .rounded(px(BUBBLE_TIGHT))
            .focus_visible(|style| style.bg(themed_rgb(ACTIVE)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.hovered != Some(id) {
                    this.hovered = Some(id);
                    this.redraw_thread(cx);
                } else if !*hovered && this.hovered == Some(id) {
                    this.hovered = None;
                    this.redraw_thread(cx);
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .when(out, |el| el.items_end())
            .when(!out, |el| el.items_start())
            .max_w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .max_w_full()
                    .children(line),
            )
            .children(reactions)
            .when(picker_open, |el| el.child(self.reaction_picker(id, cx)))
            .when(self.pin_menu == Some(id), |el| el.child(self.pin_choices(id, cx)))
    }

    pub(super) fn render_links(
        &self,
        id: MessageId,
        links: Vec<Range<usize>>,
        urls: Vec<SharedString>,
        chosen: Option<usize>,
        styled: StyledText,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = urls.len();
        let selected = chosen.unwrap_or(0).min(count - 1);
        let label = if count > 1 {
            format!(
                "Open {}, link {} of {count}. Left and right choose another link.",
                urls[selected],
                selected + 1
            )
        } else {
            format!("Open {}", urls[selected])
        };
        let store = self.store.clone();
        let clicked = urls.clone();
        let text = InteractiveText::new(SharedString::from(format!("text-{id}")), styled).on_click(
            links,
            move |ix, _, cx| {
                if let Some(url) = clicked.get(ix).cloned() {
                    store.update(cx, |store, cx| store.open_outside(url, cx));
                }
            },
        );
        pressable(div().id(SharedString::from(format!("links-{id}"))), Role::Link, label)
            .rounded(px(4.))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.is_keyboard() {
                    let url = urls[selected].clone();
                    this.store.update(cx, |store, cx| store.open_outside(url, cx));
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let step = match event.keystroke.key.as_str() {
                    "right" => 1,
                    "left" => count - 1,
                    _ => return,
                };
                this.link_choice = Some((id, (selected + step) % count));
                cx.stop_propagation();
                cx.notify();
            }))
            .child(text)
    }

    pub(super) fn hover_actions(
        &self,
        message: &Message,
        set: ActionSet,
        group: SharedString,
        pinned: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = message.id;
        let ActionSet { sent, mine, copyable, forwardable, editable, sticker } = set;
        let favorite = sticker
            && message
                .attachment
                .as_ref()
                .and_then(|attachment| attachment.path.as_ref())
                .is_some_and(|path| self.store.read(cx).is_favorite_sticker(path));
        let copied = self.copied == Some(id);
        let confirming = self.confirm_delete == Some(id);
        let starred = message.starred;
        let on_top = message.wire_id.as_ref().is_some_and(|wire| self.store.read(cx).is_pinned(wire));
        let button = |name: &'static str, glyph: &'static str| {
            let label = match name {
                "reply" => "Reply",
                "react" => "React",
                "copy" if copied => "Copied",
                "copy" => "Copy text",
                "forward" => "Forward",
                "info" => "Message info",
                "resend" => "Send this sticker again",
                "keep" if favorite => "Remove from favourite stickers",
                "keep" => "Add to favourite stickers",
                "edit" => "Edit message",
                "star" if starred => "Remove star",
                "star" => "Star message",
                "pin" if on_top => "Unpin message",
                "pin" => "Pin message",
                _ => "Delete message",
            };
            pressable(div().id(SharedString::from(format!("{name}-{id}"))), Role::Button, label)
                .focus_visible(|style| style.opacity(1.).bg(themed_rgb(FOCUS)))
                .size(px(ACTION_SIZE))
                .flex_none()
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
                .child(icon(glyph, 16., SECONDARY))
        };
        div()
            .flex()
            .flex_none()
            .gap(px(ACTION_GAP))
            .when(!pinned && !confirming && !copied && self.focused_message != Some(id), |el| el.opacity(0.))
            .group_hover(group, |style| style.opacity(1.))
            .when(sent, |el| {
                el.child(button("reply", "reply").on_click(cx.listener(move |this, _, window, cx| {
                    this.start_reply(id, window, cx)
                })))
                .child(button("react", "emoji").on_click(cx.listener(move |this, _, _, cx| {
                    this.react_menu = if this.react_menu == Some(id) { None } else { Some(id) };
                    cx.notify();
                })))
            })
            .when(copyable, |el| {
                let text = message.text.clone();
                el.child(button("copy", if copied { "one" } else { "copy" }).on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_text(id, text.clone(), cx)
                })))
            })
            .when(forwardable, |el| {
                el.child(button("forward", "forward").on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ForwardMessage(id));
                })))
            })
            .when(sticker, |el| {
                el.child(button("resend", "send").on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |store, cx| store.resend_sticker(id, cx));
                    this.show_newest(cx);
                })))
                .child(button("keep", if favorite { "heart-filled" } else { "heart" }).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.toggle_message_sticker(id, cx))
                    },
                )))
            })
            .when(mine, |el| {
                el.child(button("info", "info").on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(OpenMessageInfo(id));
                })))
            })
            .when(sent, |el| {
                el.child(button("star", if starred { "star-filled" } else { "star" }).on_click(cx.listener(
                    move |this, _, _, cx| this.store.update(cx, |store, cx| store.toggle_star(id, cx)),
                )))
                .child(button("pin", if on_top { "unpin" } else { "pin" }).on_click(cx.listener(
                    move |this, _, window, cx| this.change_pin(id, on_top, window, cx),
                )))
            })
            .when(editable, |el| {
                el.child(button("edit", "edit").on_click(cx.listener(move |this, _, window, cx| {
                    this.start_edit(id, window, cx)
                })))
            })
            .when(sent, |el| {
                if !confirming {
                    return el.child(button("delete", "trash").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.confirm_delete = Some(id);
                            cx.notify();
                        },
                    )));
                }
                el.child(
                    confirm_button(format!("delete-for-me-{id}"), "Delete for me").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.confirm_delete = None;
                            this.store
                                .update(cx, |store, cx| store.delete_for_me(id, cx));
                        }),
                    ),
                )
                .when(mine, |el| {
                    el.child(
                        confirm_button(format!("confirm-delete-{id}"), "Delete for everyone")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_delete = None;
                                this.store.update(cx, |store, cx| store.delete(id, cx));
                            })),
                    )
                })
            })
    }

    pub(super) fn reaction_picker(&self, id: MessageId, cx: &mut Context<Self>) -> impl IntoElement {
        deferred(
            div()
                .id(SharedString::from(format!("picker-{id}")))
                .absolute()
                .bottom(px(28.))
                .right(px(0.))
                .occlude()
                .flex()
                .gap(px(2.))
                .p(px(4.))
                .rounded(px(10.))
                .bg(themed_rgb(MENU))
                .border_1()
                .border_color(themed_rgb(MENU_LINE))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.react_menu = None;
                    cx.notify();
                }))
                .children(QUICK_REACTIONS.iter().map(|&emoji| {
                    pressable(
                        div().id(SharedString::from(format!("pick-{id}-{emoji}"))),
                        Role::Button,
                        format!("React with {emoji}"),
                    )
                        .size(px(32.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(text_px(18.))
                        .cursor_pointer()
                        .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.react_menu = None;
                            this.store.update(cx, |store, cx| store.react(id, emoji, cx));
                        }))
                        .font_family(EMOJI_FONT)
                        .child(emoji)
                }))
                .when(self.recorder.is_none(), |el| {
                    el.child(
                        pressable(div().id(SharedString::from(format!("pick-more-{id}"))), Role::Button, "More emoji")
                            .size(px(32.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                            .on_click(cx.listener(move |this, _, window, cx| this.react_with_any(id, window, cx)))
                            .child(icon("plus", 18., SECONDARY)),
                    )
                }),
        )
        .with_priority(2)
    }

    pub(super) fn render_media(&self, message: &Message, nest: u32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = message.id;
        let attachment = message.attachment.clone();
        let transfer = attachment.as_ref().map(|a| a.transfer).unwrap_or(Transfer::Idle);
        let status: SharedString = match transfer {
            Transfer::Loading => "Downloading…".into(),
            Transfer::Failed => "Download failed, click to retry".into(),
            Transfer::Idle => SharedString::default(),
        };
        match &message.media {
            Media::None | Media::Unsupported | Media::Notice(_) => div().into_any_element(),
            Media::Photo | Media::Sticker | Media::Video { .. } => {
                let sticker = matches!(message.media, Media::Sticker);
                let video = match message.media {
                    Media::Video { seconds, .. } => Some(seconds),
                    _ => None,
                };
                let (w, h) = photo_size(attachment.as_ref(), sticker);
                let path = attachment.as_ref().and_then(|a| a.path.clone());
                let thumb = attachment.as_ref().and_then(|a| a.thumb.clone());
                let loaded = path
                    .as_ref()
                    .filter(|_| video.is_none())
                    .and_then(|path| picture(path, Fit::Bubble, window, cx));
                let shown: AnyElement = match (loaded, thumb) {
                    (Some(photo), _) => img(photo)
                        .size_full()
                        .object_fit(if sticker { ObjectFit::Contain } else { ObjectFit::Cover })
                        .into_any_element(),
                    (None, Some(thumb)) => img(thumb).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                    (None, None) if path.is_some() => div().into_any_element(),
                    (None, None) => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("photo", 28., tertiary()))
                        .into_any_element(),
                };
                let clickable = attachment.is_some();
                let is_video = video.is_some();
                div()
                    .id(SharedString::from(format!("media-{id}")))
                    .relative()
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .when(!sticker, |el| el.bg(themed_rgb(nest)))
                    .when(clickable && !sticker, |el| {
                        pressable(el, Role::Button, if is_video { "Open video" } else { "Open photo" })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_lightbox(id, window, cx);
                        }))
                    })
                    .child(shown)
                    .when_some(video, |el, seconds| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .size(px(44.))
                                        .rounded_full()
                                        .bg(rgba(0x000000aa))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon("play", 20., STRONG)),
                                ),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom(px(6.))
                                .right(px(8.))
                                .text_size(text_px(11.5))
                                .text_color(themed_rgb(STRONG))
                                .child(duration(seconds)),
                        )
                    })
                    .when(!status.is_empty(), |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(6.))
                                .left(px(8.))
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(rgba(0x000000aa))
                                .text_size(text_px(11.5))
                                .text_color(themed_rgb(STRONG))
                                .child(status.clone()),
                        )
                    })
                    .into_any_element()
            }
            Media::Voice(note) => self.voice_note(id, note, nest, status, cx).into_any_element(),
            Media::File(file) => {
                let meta = if status.is_empty() { file.meta.clone() } else { status };
                div()
                    .id(SharedString::from(format!("file-{id}")))
                    .when(attachment.is_some(), |el| {
                        pressable(el, Role::Button, format!("Open {}", file.name)).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            this.store
                                .update(cx, |store, cx| store.download(id, AfterDownload::Open, cx));
                            cx.notify();
                        }))
                    })
                    .child(media_card("doc", file.name.clone(), meta, nest))
                    .into_any_element()
            }
            Media::Location { lat, lng } => {
                let meta = format!("{lat:.5}, {lng:.5}").into();
                self.place_card(id, (*lat, *lng), "Location", meta, nest, cx)
            }
            Media::LiveLocation(live) => {
                let meta = live.status(message.sent_at, crate::model::now()).into();
                self.place_card(id, (live.lat, live.lng), "Live location", meta, nest, cx)
            }
            Media::Contact { name, number } => {
                let person = SharedContact {
                    name: name.clone(),
                    number: number.clone(),
                };
                self.contact_card(id, 0, &person, nest, cx)
            }
            Media::Contacts(people) => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(people.iter().enumerate().map(|(ix, person)| self.contact_card(id, ix, person, nest, cx)))
                .into_any_element(),
            Media::Poll(poll) => self.render_poll(id, poll, nest, cx).into_any_element(),
            Media::ViewOnce(label) => {
                media_card("photo", label.clone(), "Open it on your phone to see it".into(), nest).into_any_element()
            }
        }
    }

    pub(super) fn place_card(
        &self,
        id: MessageId,
        (lat, lng): (f64, f64),
        title: &'static str,
        meta: SharedString,
        nest: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let url: SharedString = format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lng}#map=16/{lat}/{lng}").into();
        pressable(
            div().id(SharedString::from(format!("place-{id}"))),
            Role::Link,
            format!("Open {} on the map", title.to_lowercase()),
        )
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |store, cx| store.open_outside(url.clone(), cx));
            }))
            .child(media_card("place", title.into(), meta, nest))
            .into_any_element()
    }

    pub(super) fn contact_card(
        &self,
        id: MessageId,
        ix: usize,
        person: &SharedContact,
        nest: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let SharedContact { name, number } = person.clone();
        let meta: SharedString = if number.is_empty() {
            "Contact card".into()
        } else {
            format!("{number} · click to copy").into()
        };
        let jid = contact_jid(&number);
        let saved = jid.as_deref().is_some_and(|jid| self.store.read(cx).is_saved_contact(jid));
        let copy = number.clone();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(themed_rgb(nest))
            .child(
                div()
                    .id(SharedString::from(format!("contact-{id}-{ix}")))
                    .flex_1()
                    .when(!number.is_empty(), |el| {
                        pressable(el, Role::Button, format!("Copy the number of {name}"))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()));
                            })
                    })
                    .child(media_card("dot", name.clone(), meta, nest)),
            )
            .when_some(jid, |el, jid| {
                let chat = jid.clone();
                let shown = name.clone();
                let action = if saved {
                    div()
                        .flex()
                        .justify_center()
                        .text_size(text_px(12.5))
                        .text_color(themed_rgb(tertiary()))
                        .child("Saved")
                        .into_any_element()
                } else {
                    let shown = name.clone();
                    text_button(SharedString::from(format!("contact-save-{id}-{ix}")), "Save", false)
                        .aria_label(format!("Save {name} to your contacts"))
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.save_contact(jid.clone(), shown.to_string(), cx));
                        }))
                        .into_any_element()
                };
                el.child(
                    text_button(SharedString::from(format!("contact-message-{id}-{ix}")), "Message", false)
                        .aria_label(format!("Message {name}"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(MessageContact {
                                jid: chat.clone(),
                                name: shown.to_string(),
                            });
                        })),
                )
                .child(div().min_w(px(60.)).mr(px(8.)).flex().justify_center().child(action))
            })
            .into_any_element()
    }

    pub(super) fn render_poll(&self, id: MessageId, poll: &PollInfo, nest: u32, cx: &mut Context<Self>) -> impl IntoElement {
        let total: u32 = poll.options.iter().map(|o| o.votes).sum::<u32>().max(1);
        div()
            .w(px(360.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(themed_rgb(nest))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(text_px(14.)).child(poll.question.clone()))
            .child(
                div()
                    .text_size(text_px(11.5))
                    .text_color(themed_rgb(tertiary()))
                    .child(if poll.multiple { "Select one or more" } else { "Select one" }),
            )
            .children(poll.options.iter().enumerate().map(|(ix, option)| {
                let share = option.votes as f32 / total as f32;
                pressable(
                    div().id(SharedString::from(format!("poll-{id}-{ix}"))),
                    if poll.multiple { Role::CheckBox } else { Role::RadioButton },
                    format!("{}, {} votes", option.name, option.votes),
                )
                    .aria_toggled(if option.mine { Toggled::True } else { Toggled::False })
                    .relative()
                    .h(px(34.))
                    .rounded(px(7.))
                    .overflow_hidden()
                    .bg(themed_rgb(FILE_ICON))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |store, cx| store.vote(id, ix, cx));
                    }))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .bottom_0()
                            .w(relative(share))
                            .bg(themed_rgb(if option.mine { 0x4a4a4a } else { 0x363636 })),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(themed_rgb(if option.mine { STRONG } else { tertiary() }))
                                    .when(option.mine, |el| el.bg(themed_rgb(STRONG))),
                            )
                            .child(div().flex_1().truncate().child(option.name.clone()))
                            .child(
                                div()
                                    .text_size(text_px(12.))
                                    .text_color(themed_rgb(SECONDARY))
                                    .child(option.votes.to_string()),
                            ),
                    )
            }))
    }
}

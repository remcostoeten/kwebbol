use super::*;

impl Conversation {
    pub(super) fn gallery(&self, cx: &App) -> Vec<MessageId> {
        self.store
            .read(cx)
            .current()
            .map(|chat| {
                chat.messages
                    .iter()
                    .filter(|m| {
                        !m.revoked
                            && m.attachment.is_some()
                            && matches!(m.media, Media::Photo | Media::Video { .. })
                    })
                    .map(|m| m.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn lightbox_open(&self) -> bool {
        self.lightbox.is_some()
    }

    pub fn open_lightbox(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        self.lightbox = Some(id);
        self.saved = None;
        self.store
            .update(cx, |store, cx| store.download(id, AfterDownload::Show, cx));
        self.follow_video(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn close_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lightbox.take().is_some() {
            self.video = None;
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub fn seeking_video(&self, window: &Window, cx: &App) -> bool {
        self.video
            .as_ref()
            .is_some_and(|(_, player)| player.read(cx).slider_focused(window))
    }

    pub(super) fn follow_video(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let message = self
            .lightbox
            .and_then(|id| store.current()?.messages.iter().find(|m| m.id == id));
        let wanted = match message.map(|m| (m.id, &m.media, m.attachment.as_ref().and_then(|a| a.path.clone()))) {
            Some((id, Media::Video { seconds, gif }, Some(path))) => Some((id, path, *seconds, *gif)),
            _ => None,
        };
        let Some((id, path, seconds, gif)) = wanted else {
            if self.video.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self.video.as_ref().is_some_and(|(shown, _)| *shown == id) {
            return;
        }
        self.stop_playback(cx);
        let player = cx.new(|cx| VideoPlayer::new(path, gif, seconds, cx));
        self.video = Some((id, player));
        cx.notify();
    }

    pub fn step_lightbox(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.lightbox else {
            return;
        };
        let gallery = self.gallery(cx);
        let Some(at) = gallery.iter().position(|&id| id == current) else {
            return;
        };
        let next = at as isize + step;
        if next >= 0 && (next as usize) < gallery.len() {
            self.open_lightbox(gallery[next as usize], window, cx);
        }
    }

    pub(super) fn render_lightbox(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.lightbox?;
        let chat = self.store.read(cx).current()?;
        let message = chat.messages.iter().find(|m| m.id == id)?.clone();
        let gallery = self.gallery(cx);
        let at = gallery.iter().position(|&m| m == id).unwrap_or(0);
        let attachment = message.attachment.clone();
        let path = attachment.as_ref().and_then(|a| a.path.clone());
        let thumb = attachment.as_ref().and_then(|a| a.thumb.clone());
        let loading = attachment.as_ref().is_some_and(|a| a.transfer == Transfer::Loading);
        let failed = attachment.as_ref().is_some_and(|a| a.transfer == Transfer::Failed);
        let video = matches!(message.media, Media::Video { .. });
        let chat_name = chat.name.clone();
        let photo = path
            .as_ref()
            .filter(|_| !video)
            .and_then(|path| picture(path, Fit::Full, window, cx));
        let frame = gpui_kit::component::window_paddings(window);
        let viewport = window.viewport_size() - size(frame.left + frame.right, frame.top + frame.bottom);
        let natural = attachment
            .as_ref()
            .filter(|a| a.width > 0 && a.height > 0)
            .map(|a| (a.width as f32, a.height as f32))
            .or_else(|| {
                photo.as_ref().map(|photo| {
                    let size = photo.size(0);
                    (size.width.0 as f32, size.height.0 as f32)
                })
            })
            .unwrap_or((4., 3.));
        let room_w = (f32::from(viewport.width) / zoom() - 168.).max(100.);
        let room_h = (f32::from(viewport.height) / zoom() - 60. - 16. - if message.text.is_empty() { 0. } else { 64. }).max(100.);
        let scale = (room_w / natural.0).min(room_h / natural.1);
        let (fit_w, fit_h) = (natural.0 * scale, natural.1 * scale);
        let subtitle = format!(
            "{} · {}",
            message.sender.label(),
            message.sent_at.format("%-d %B %Y, %H:%M")
        );
        let decoding = path.is_some() && !video && photo.is_none();
        let shown: AnyElement = match (photo, thumb) {
            (Some(photo), _) => img(photo).w(px(fit_w)).h(px(fit_h)).into_any_element(),
            (None, Some(thumb)) => img(thumb)
                .w(px(fit_w))
                .h(px(fit_h))
                .opacity(if video || decoding { 1. } else { 0.6 })
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };
        let note: Option<&str> = match (video, failed) {
            (true, true) => Some("This video could not be downloaded"),
            (false, true) => Some("This photo could not be downloaded"),
            (true, false) if path.is_none() => Some("Loading the video…"),
            (false, false) if loading || path.is_none() => Some("Loading the full photo…"),
            _ => None,
        };
        let player = self
            .video
            .as_ref()
            .filter(|(shown, _)| *shown == id)
            .map(|(_, player)| player.clone());
        let bar_button = |name: &'static str, label: SharedString| {
            pressable(div().id(name), Role::Button, label.clone())
                .focus_visible(|style| style.bg(rgba(0xffffff3d)))
                .h(px(32.))
                .px(px(12.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff1f)))
                .child(label)
        };
        let arrow = |name: &'static str, glyph: &'static str| {
            let label = if glyph == "‹" { "Previous photo" } else { "Next photo" };
            pressable(div().id(name), Role::Button, label)
                .focus_visible(|style| style.bg(rgba(0xffffff3d)))
                .absolute()
                .top(relative(0.5))
                .mt(px(-22.))
                .size(px(44.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0xffffff14))
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff2e)))
                .child(div().text_size(text_px(20.)).child(glyph))
        };
        let open_path_target = path.clone();
        let save_path = path.clone();
        let saved = self.saved.as_ref().filter(|(owner, _)| *owner == id).map(|(_, text)| text.clone());
        let saved_label = if saved.is_some() { "Saved to Downloads" } else { "Save" };
        let element = div()
            .id("lightbox")
            .occlude()
            .w(viewport.width)
            .h(viewport.height)
            .bg(rgba(0x000000fa))
            .text_color(rgb(LIGHTBOX_INK))
            .flex()
            .flex_col()
            .on_click(cx.listener(|this, _, window, cx| this.close_lightbox(window, cx)))
            .child(
                div()
                    .flex_none()
                    .h(px(60.))
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(chat_name))
                            .child(div().truncate().text_size(text_px(12.5)).text_color(rgb(LIGHTBOX_QUIET)).child(subtitle)),
                    )
                    .child(
                        div()
                            .text_size(text_px(12.5))
                            .text_color(rgb(LIGHTBOX_QUIET))
                            .mr(px(8.))
                            .child(format!("{} of {}", at + 1, gallery.len())),
                    )
                    .when_some(open_path_target, |el, target| {
                        el.child(
                            bar_button("lightbox-open", if video { "Play in your video player".into() } else { "Open".into() })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.store.update(cx, |store, cx| store.open_outside(target.clone(), cx));
                                })),
                        )
                    })
                    .when(video && path.is_none(), |el| {
                        el.child(
                            bar_button("lightbox-fetch", "Download and play".into()).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.store.update(cx, |store, cx| store.download(id, AfterDownload::Show, cx));
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when_some(save_path, |el, target| {
                        el.child(bar_button("lightbox-save", saved_label.into()).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.save_to_downloads(target.clone(), cx);
                            },
                        )))
                    })
                    .child(
                        bar_button("lightbox-close", "Close".into()).on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_lightbox(window, cx);
                        })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .px(px(84.))
                    .pb(px(16.))
                    .child(
                        div().size_full().flex().items_center().justify_center().child(
                        div()
                            .id("lightbox-picture")
                            .w(px(fit_w))
                            .h(px(fit_h))
                            .relative()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(shown)
                            .when_some(player, |el, player| el.child(div().absolute().inset_0().child(player)))
                            .when_some(note, |el, note| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(px(16.))
                                        .left_0()
                                        .right_0()
                                        .flex()
                                        .justify_center()
                                        .child(
                                            div()
                                                .px(px(12.))
                                                .py(px(6.))
                                                .rounded(px(8.))
                                                .bg(rgba(0x000000cc))
                                                .text_size(text_px(12.5))
                                                .child(note),
                                        ),
                                )
                            }),
                        ),
                    )
                    .when(at > 0, |el| {
                        el.child(arrow("lightbox-prev", "‹").left(px(20.)).on_click(cx.listener(
                            |this, _, window, cx| {
                                cx.stop_propagation();
                                this.step_lightbox(-1, window, cx);
                            },
                        )))
                    })
                    .when(at + 1 < gallery.len(), |el| {
                        el.child(arrow("lightbox-next", "›").right(px(20.)).on_click(cx.listener(
                            |this, _, window, cx| {
                                cx.stop_propagation();
                                this.step_lightbox(1, window, cx);
                            },
                        )))
                    })
                    .when_some(saved, |el, saved| {
                        el.child(
                            div().absolute().top_0().left_0().right_0().px(px(16.)).flex().justify_center().child(
                                div()
                                    .max_w_full()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(rgba(0x000000cc))
                                    .text_size(text_px(12.5))
                                    .child(saved),
                            ),
                        )
                    }),
            )
            .when(!message.text.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .flex()
                        .justify_center()
                        .px(px(84.))
                        .pb(px(24.))
                        .child(
                            div()
                                .max_w(px(720.))
                                .text_size(text_px(14.))
                                .line_height(text_px(20.))
                                .child(message.text.clone()),
                        ),
                )
            });
        Some(
            deferred(
                anchored()
                    .position(point(frame.left, frame.top))
                    .position_mode(AnchoredPositionMode::Window)
                    .child(element),
            )
            .with_priority(5)
            .into_any_element(),
        )
    }
}

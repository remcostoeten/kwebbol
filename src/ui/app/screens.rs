use super::*;

pub(super) fn banner(id: &'static str, message: SharedString, action: Stateful<Div>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Alert)
        .aria_label(message.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(16.))
        .py(px(10.))
        .bg(themed_rgb(ACCENT))
        .text_color(themed_rgb(ON_ACCENT))
        .child(div().min_w(px(0.)).child(message))
        .child(action)
}

pub(super) fn banner_button(id: &'static str, name: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .focusable()
        .tab_index(0)
        .flex_none()
        .px(px(8.))
        .py(px(4.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG)))
        .focus_visible(|style| style.bg(themed_rgb(FOCUS)).text_color(themed_rgb(STRONG)))
        .child(label)
}

pub(super) fn qr_image(code: &str) -> Option<Arc<Image>> {
    let qr = QrCode::new(code.as_bytes()).ok()?;
    let width = qr.width();
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {width}" shape-rendering="crispEdges"><rect width="{width}" height="{width}" fill="#fff"/>"##
    );
    for (ix, color) in qr.to_colors().into_iter().enumerate() {
        if color == Color::Dark {
            svg.push_str(&format!(
                r##"<rect x="{}" y="{}" width="1" height="1" fill="#000"/>"##,
                ix % width,
                ix / width
            ));
        }
    }
    svg.push_str("</svg>");
    Some(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
}

impl Messenger {
    pub(super) fn open_new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name or phone number with country code"));
        let subscription = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            match event {
                InputEvent::Change => {
                    this.new_chat_query = input.read(cx).value().to_string();
                    let targets = this.search_new_chat_targets(cx);
                    this.new_chat_targets = targets;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some((jid, name)) = this.new_chat_targets.first().cloned() {
                        this.start_chat(jid, name, window, cx);
                    }
                }
                _ => {}
            }
        });
        self._subscriptions.push(subscription);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.new_chat_query.clear();
        self.new_chat_targets = self.search_new_chat_targets(cx);
        self.new_chat_contacts_revision = self.store.read(cx).contacts_revision();
        self.new_chat = Some(input);
        cx.notify();
    }

    pub(super) fn search_new_chat_targets(&self, cx: &App) -> Vec<(String, String)> {
        let query = self.new_chat_query.trim();
        let digits: String = query.chars().filter(char::is_ascii_digit).collect();
        let looks_like_number = digits.len() >= 8
            && query.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '(' | ')'));
        let mut targets = Vec::new();
        if looks_like_number {
            let digits = digits.trim_start_matches("00").to_string();
            targets.push((format!("{digits}@s.whatsapp.net"), String::new()));
        }
        targets.extend(self.store.read(cx).contacts(query));
        targets
    }

    pub(super) fn start_chat(&mut self, jid: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.store.update(cx, |store, cx| store.start_chat(jid, name, cx));
        self.new_chat = None;
        self.open_chat(id, window, cx);
    }

    pub(super) fn render_new_chat(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let targets = self.new_chat_targets.clone();
        let input = self.new_chat.clone();
        deferred(
            div()
                .id("new-chat-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x000000b0))
                .flex()
                .justify_center()
                .pt(px(120.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.new_chat = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("new-chat")
                        .role(Role::Dialog)
                        .aria_label("New chat")
                        .tab_group()
                        .w(px(480.))
                        .max_h(px(520.))
                        .p(px(16.))
                        .rounded(px(14.))
                        .bg(themed_rgb(SHEET))
                        .border_1()
                        .border_color(themed_rgb(MENU_LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(div().text_size(text_px(18.)).font_weight(FontWeight(650.)).px(px(4.)).child("New chat"))
                        .child(
                            div()
                                .h(px(38.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .bg(themed_rgb(FIELD))
                                .flex()
                                .items_center()
                                .when_some(input, |el, input| {
                                    el.child(div().flex_1().child(Input::new(&input).appearance(false)))
                                }),
                        )
                        .child(
                            div()
                                .id("new-chat-results")
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .when(targets.is_empty(), |el| {
                                    el.child(
                                        div().py(px(12.)).child(
                                            gpui_empty_states::EmptyState::new("new-chat-empty", "No matching contacts")
                                                .description("Type a name from your contacts, or a number with its country code, like +31 6 12345678.")
                                                .illustration(gpui_empty_states::Illustration::Search)
                                                .colors(crate::ui::parts::empty_colors(SHEET))
                                                .animated(true),
                                        ),
                                    )
                                })
                                .children(targets.into_iter().enumerate().map(|(ix, (jid, name))| {
                                    let number = crate::model::phone_label(&jid);
                                    let title = if name.is_empty() { format!("Message {number}") } else { name.clone() };
                                    let (target_jid, target_name) = (jid.clone(), name.clone());
                                    div()
                                        .id(("new-chat-target", ix))
                                        .role(Role::Button)
                                        .aria_label(title.clone())
                                        .aria_description(number.clone())
                                        .focusable()
                                        .tab_index(0)
                                        .focus_visible(|style| style.bg(themed_rgb(FOCUS)))
                                        .flex()
                                        .items_center()
                                        .gap(px(12.))
                                        .px(px(10.))
                                        .py(px(8.))
                                        .rounded(px(8.))
                                        .cursor_pointer()
                                        .when(ix == 0, |el| el.bg(themed_rgb(ACTIVE)))
                                        .hover(|s| s.bg(themed_rgb(HOVER)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_chat(target_jid.clone(), target_name.clone(), window, cx)
                                        }))
                                        .child(crate::ui::parts::avatar(
                                            crate::model::initials(if name.is_empty() { &number } else { &name }),
                                            crate::model::tint_for(&jid),
                                            32.,
                                        ))
                                        .child(
                                            div()
                                                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                                                .child(div().text_size(text_px(12.)).text_color(themed_rgb(tertiary())).child(number)),
                                        )
                                })),
                        )
                        .focus_trap("new-chat-trap", &self.dialog_focus),
                ),
        )
        .with_priority(3)
    }

    pub(super) fn render_closed(&self, reason: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("messages-closed")
                    .role(Role::Alert)
                    .aria_label(format!("Your messages could not be opened: {reason}"))
                    .w(px(460.))
                    .p(px(32.))
                    .rounded(px(14.))
                    .bg(themed_rgb(SHEET))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(text_px(22.))
                            .line_height(text_px(28.))
                            .font_weight(FontWeight(650.))
                            .child("Your messages could not be opened"),
                    )
                    .child(div().text_color(themed_rgb(SECONDARY)).child(reason))
                    .child(
                        div()
                            .text_color(themed_rgb(tertiary()))
                            .child("Nothing was changed or removed. Fix the cause, then try again."),
                    )
                    .child(
                        text_button("reopen", "Try again", true).on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| store.open_database(cx));
                        })),
                    ),
            )
    }

    pub(super) fn render_pairing(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let failed = store.stopped().is_some();
        let connecting = store.link() == Link::Connecting && self.qr.is_none();
        let step = |number: &'static str, text: &'static str| {
            div()
                .flex()
                .gap(px(12.))
                .child(
                    div()
                        .size(px(22.))
                        .flex_none()
                        .rounded_full()
                        .bg(themed_rgb(NEST))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(text_px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(number),
                )
                .child(div().text_color(themed_rgb(SECONDARY)).line_height(text_px(22.)).child(text))
        };
        let scan_step = if self.phone_link.is_some() {
            "Tap Link a device, then Link with phone number instead."
        } else {
            "Tap Link a device and scan this code."
        };
        let qr: AnyElement = match &self.qr {
            Some((_, image)) => div()
                .size(px(280.))
                .rounded(px(12.))
                .bg(themed_rgb(STRONG))
                .p(px(14.))
                .child(img(image.clone()).size_full())
                .into_any_element(),
            None => div()
                .size(px(280.))
                .rounded(px(12.))
                .bg(themed_rgb(BAND))
                .flex()
                .items_center()
                .justify_center()
                .text_color(themed_rgb(tertiary()))
                .child(match (failed, connecting) {
                    (true, _) => "Not connected",
                    (false, true) => "Connecting to WhatsApp…",
                    (false, false) => "Preparing a code…",
                })
                .into_any_element(),
        };
        let code: AnyElement = match &self.phone_link {
            Some((view, _)) => view.clone().into_any_element(),
            None => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .child(qr)
                .when(!failed, |el| {
                    el.child(
                        text_button("link-with-number", "Link with phone number", false)
                            .on_click(cx.listener(|this, _, window, cx| this.open_phone_link(window, cx))),
                    )
                })
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(56.))
                    .p(px(40.))
                    .rounded(px(14.))
                    .bg(themed_rgb(SHEET))
                    .child(
                        div()
                            .w(px(340.))
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .child(
                                div()
                                    .text_size(text_px(26.))
                                    .line_height(text_px(30.))
                                    .font_weight(FontWeight(650.))
                                    .child("Link your WhatsApp"),
                            )
                            .child(
                                div()
                                    .text_color(themed_rgb(tertiary()))
                                    .mb(px(6.))
                                    .child("Kwebbol links as a companion device, like WhatsApp Web. Your phone stays the main device."),
                            )
                            .child(step("1", "Open WhatsApp on your phone."))
                            .child(step("2", "Go to Settings, then Linked devices."))
                            .child(step("3", scan_step)),
                    )
                    .child(code),
            )
    }
}

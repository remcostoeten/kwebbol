use gpui_kit::component::FocusTrapElement;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::{ChatId, Filter, MessageId};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::parts::{avatar, pressable, text_button};

const SHOWN_CHATS: usize = 60;

pub struct ForwardClosed;

pub struct ForwardSheet {
    store: Entity<Store>,
    message: MessageId,
    preview: SharedString,
    search: Entity<InputState>,
    chosen: Vec<ChatId>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ForwardClosed> for ForwardSheet {}

impl ForwardSheet {
    pub fn new(store: Entity<Store>, message: MessageId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats"));
        let subscriptions = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        let preview = store
            .read(cx)
            .current()
            .and_then(|chat| chat.messages.iter().find(|m| m.id == message))
            .map(|m| match m.media.summary() {
                Some(summary) if m.text.is_empty() => summary,
                Some(summary) => format!("{summary}: {}", m.text).into(),
                None => m.text.clone(),
            })
            .unwrap_or_default();
        search.update(cx, |state, cx| state.focus(window, cx));
        Self {
            store,
            message,
            preview,
            search,
            chosen: Vec::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn toggle(&mut self, id: &ChatId, cx: &mut Context<Self>) {
        match self.chosen.iter().position(|chosen| chosen == id) {
            Some(at) => {
                self.chosen.remove(at);
            }
            None => self.chosen.push(id.clone()),
        }
        cx.notify();
    }

    fn forward(&mut self, cx: &mut Context<Self>) {
        if self.chosen.is_empty() {
            return;
        }
        let (message, targets) = (self.message, self.chosen.clone());
        self.store.update(cx, |store, cx| store.forward(message, &targets, cx));
        cx.emit(ForwardClosed);
    }

    fn render_chats(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_string();
        let chats: Vec<_> = self
            .store
            .read(cx)
            .visible_chats(Filter::All, &query)
            .into_iter()
            .take(SHOWN_CHATS)
            .map(|chat| (chat.id.clone(), chat.name.clone(), chat.initials.clone(), chat.tint))
            .collect();
        div()
            .id("forward-chats")
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_h(px(0.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .when(chats.is_empty(), |el| {
                el.child(div().px(px(10.)).py(px(12.)).text_color(themed_rgb(tertiary())).child("No matching chats"))
            })
            .children(chats.into_iter().enumerate().map(|(ix, (id, name, initials, tint))| {
                let on = self.chosen.contains(&id);
                pressable(div().id(("forward-chat", ix)), Role::CheckBox, name.clone())
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(on, |el| el.bg(themed_rgb(ACTIVE)))
                    .when(!on, |el| el.hover(|style| style.bg(themed_rgb(HOVER))))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx)))
                    .child(avatar(initials, tint, 30.))
                    .child(div().flex_1().min_w(px(0.)).truncate().font_weight(FontWeight::MEDIUM).child(name))
                    .child(
                        div()
                            .size(px(16.))
                            .flex_none()
                            .rounded(px(5.))
                            .bg(themed_rgb(if on { ACCENT } else { FILE_ICON })),
                    )
            }))
    }
}

fn chats_label(chats: usize) -> String {
    if chats == 1 { "1 chat".to_string() } else { format!("{chats} chats") }
}

impl Render for ForwardSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = !self.chosen.is_empty();
        div()
            .id("forward-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000b0))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ForwardClosed)))
            .child(
                div()
                    .id("forward-sheet")
                    .role(Role::Dialog)
                    .aria_label("Forward message")
                    .tab_group()
                    .w(px(440.))
                    .max_h(px(600.))
                    .p(px(16.))
                    .rounded(px(14.))
                    .bg(themed_rgb(SHEET))
                    .border_1()
                    .border_color(themed_rgb(MENU_LINE))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_size(text_px(18.)).font_weight(FontWeight(650.)).px(px(4.)).child("Forward message"))
                    .when(!self.preview.is_empty(), |el| {
                        el.child(
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(themed_rgb(FIELD))
                                .text_size(text_px(12.5))
                                .text_color(themed_rgb(SECONDARY))
                                .truncate()
                                .child(self.preview.clone()),
                        )
                    })
                    .child(
                        div()
                            .h(px(38.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .bg(themed_rgb(FIELD))
                            .flex()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.search).appearance(false))),
                    )
                    .child(self.render_chats(cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(
                                text_button("forward-cancel", "Cancel", false)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ForwardClosed))),
                            )
                            .child(
                                text_button(
                                    "forward-send",
                                    if ready {
                                        format!("Forward to {}", chats_label(self.chosen.len()))
                                    } else {
                                        "Pick chats to forward to".to_string()
                                    },
                                    ready,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.forward(cx))),
                            ),
                    )
                    .focus_trap("forward-trap", &self.focus),
            )
    }
}

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Conversation, column};
use crate::marked::PinFor;
use crate::model::MessageId;
use crate::palette::px;
use crate::palette::*;
use crate::ui::parts::{icon, pressable};

impl Conversation {
    pub(super) fn change_pin(
        &mut self,
        id: MessageId,
        pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pinned {
            self.store
                .update(cx, |store, cx| store.pin_message(id, None, cx));
            return;
        }
        self.react_menu = None;
        self.pin_menu = Some(id);
        window.focus(&self.pin_focus, cx);
        cx.notify();
    }

    /**
     * @name close_pin_menu
     * @description Closes the choice of how long to pin a message and gives the focus back to that message.
     *
     * @example
     * if conversation.close_pin_menu(window, cx) { return; }
     */
    pub fn close_pin_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.pin_menu.take() else {
            return false;
        };
        if let Some(message) = self.message_focus.get(&id) {
            window.focus(message, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn pin_choices(&self, id: MessageId, cx: &mut Context<Self>) -> impl IntoElement {
        deferred(
            div()
                .id(SharedString::from(format!("pin-choices-{id}")))
                .role(Role::Menu)
                .aria_label("How long to pin this message")
                .absolute()
                .bottom(px(28.))
                .right(px(0.))
                .occlude()
                .flex()
                .items_center()
                .gap(px(2.))
                .p(px(4.))
                .rounded(px(10.))
                .bg(themed_rgb(MENU))
                .border_1()
                .border_color(themed_rgb(MENU_LINE))
                .text_size(text_px(12.5))
                .whitespace_nowrap()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.pin_menu = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .px(px(8.))
                        .text_color(themed_rgb(SECONDARY))
                        .child("Pin for"),
                )
                .children(PinFor::ALL.into_iter().enumerate().map(|(ix, length)| {
                    pressable(
                        div().id(SharedString::from(format!("pin-{id}-{ix}"))),
                        Role::MenuItem,
                        format!("Pin for {}", length.label()),
                    )
                    .when(ix == 0, |el| el.track_focus(&self.pin_focus))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_pin_menu(window, cx);
                        this.store
                            .update(cx, |store, cx| store.pin_message(id, Some(length), cx));
                    }))
                    .child(length.label())
                })),
        )
        .with_priority(2)
    }

    pub(super) fn render_pin(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pin = self.store.read(cx).pin()?.clone();
        let wire_id = pin.wire_id.to_string();
        let bar = pressable(
            div().id("pinned-message"),
            Role::Button,
            format!("Show the pinned message from {}: {}", pin.sender, pin.text),
        )
        .h(px(32.))
        .px(px(10.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(text_px(12.5))
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(MENU_HOVER)))
        .on_click(cx.listener(move |this, _, _, cx| this.show_message(wire_id.clone(), cx)))
        .child(icon("pin", 15., SECONDARY))
        .child(
            div()
                .flex_none()
                .max_w(px(160.))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(pin.sender),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_color(themed_rgb(SECONDARY))
                .child(pin.text),
        );
        Some(
            div()
                .flex_none()
                .border_b_1()
                .border_color(themed_rgb(LINE))
                .child(column().py(px(4.)).child(bar))
                .into_any_element(),
        )
    }
}

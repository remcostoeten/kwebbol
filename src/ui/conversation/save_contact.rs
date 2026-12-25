use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;

use super::{Conversation, column, placeholder_for};
use crate::cards::savable_number;
use crate::model::{ChatId, phone_label};
use crate::palette::px;
use crate::palette::*;
use crate::ui::parts::text_button;

impl Conversation {
    fn unsaved_number(&self, cx: &App) -> Option<ChatId> {
        let store = self.store.read(cx);
        let chat = store.current()?;
        let unsaved = !chat.group
            && savable_number(&chat.id)
            && !store.is_saved_contact(&chat.id)
            && store.syncing().is_none();
        unsaved.then(|| chat.id.clone())
    }

    fn start_save_contact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_typed_contact(window, cx);
                }
            });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.naming = Some((input, subscription));
        cx.notify();
    }

    fn save_typed_contact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(jid), Some((input, _))) = (self.unsaved_number(cx), &self.naming) else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        self.naming = None;
        self.store.update(cx, |store, cx| {
            store.save_contact(jid.to_string(), name, cx)
        });
        let placeholder = placeholder_for(&self.store, cx);
        self.composer.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx)
        });
        self.focus_composer(window, cx);
        cx.notify();
    }

    /**
     * @name cancel_save_contact
     * @description Closes the name field for a new contact. Returns whether it was open.
     *
     * @example
     * if conversation.cancel_save_contact(window, cx) { return; }
     */
    pub fn cancel_save_contact(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.naming.take().is_none() {
            return false;
        }
        self.focus_composer(window, cx);
        cx.notify();
        true
    }

    pub(super) fn render_save_contact(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let jid = self.unsaved_number(cx)?;
        let row = column()
            .min_h(px(48.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(8.));
        let row = match &self.naming {
            None => row
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_color(themed_rgb(SECONDARY))
                        .child(format!("{} is not in your contacts.", phone_label(&jid))),
                )
                .child(
                    text_button("save-contact-open", "Save contact", false).on_click(
                        cx.listener(|this, _, window, cx| this.start_save_contact(window, cx)),
                    ),
                ),
            Some((input, _)) => row
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(32.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .bg(themed_rgb(NEST))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(Input::new(input).appearance(false)),
                        ),
                )
                .child(text_button("save-contact", "Save", true).on_click(
                    cx.listener(|this, _, window, cx| this.save_typed_contact(window, cx)),
                ))
                .child(
                    text_button("save-contact-cancel", "Cancel", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.cancel_save_contact(window, cx);
                        },
                    )),
                ),
        };
        Some(
            div()
                .flex_none()
                .border_b_1()
                .border_color(themed_rgb(LINE))
                .child(row)
                .into_any_element(),
        )
    }
}

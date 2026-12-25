use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::cards::contact_jid;
use crate::palette::px;
use crate::palette::*;
use crate::store::{CodeLink, Store};
use crate::ui::attach::card_field;
use crate::ui::parts::text_button;

const NUMBER_HINT: &str = "Start with + and your country code, such as +31 6 12345678.";

pub struct PhoneLinkClosed;

pub struct PhoneLink {
    store: Entity<Store>,
    number: Entity<InputState>,
    focus: FocusHandle,
    rejected: bool,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<PhoneLinkClosed> for PhoneLink {}

impl PhoneLink {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let number = cx.new(|cx| InputState::new(window, cx).placeholder("+31 6 12345678"));
        let subscriptions = [
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&number, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.rejected = false;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.request(window, cx),
                _ => {}
            }),
        ];
        number.update(cx, |state, cx| state.focus(window, cx));
        Self {
            store,
            number,
            focus: cx.focus_handle(),
            rejected: false,
            _subscriptions: subscriptions,
        }
    }

    fn digits(&self, cx: &App) -> Option<String> {
        let jid = contact_jid(&self.number.read(cx).value())?;
        jid.split_once('@').map(|(digits, _)| digits.to_string())
    }

    fn request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(number) = self.digits(cx) else {
            self.rejected = true;
            cx.notify();
            return;
        };
        // The field goes away, and keys stop arriving when nothing has the focus.
        self.focus.focus(window, cx);
        self.store.update(cx, |store, cx| store.request_link_code(number, cx));
    }

    fn render_form(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.digits(cx).is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_color(themed_rgb(SECONDARY))
                    .child("Your phone number, with the country code"),
            )
            .child(card_field(&self.number))
            .children(self.rejected.then(|| {
                div()
                    .id("link-number-hint")
                    .role(Role::Status)
                    .aria_label(NUMBER_HINT)
                    .text_color(themed_rgb(SECONDARY))
                    .child(NUMBER_HINT)
            }))
            .child(
                div().flex().child(
                    text_button("get-link-code", "Get code", ready)
                        .on_click(cx.listener(|this, _, window, cx| this.request(window, cx))),
                ),
            )
    }
}

fn note(text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    div()
        .id("link-code-note")
        .role(Role::Status)
        .aria_label(text.clone())
        .text_color(themed_rgb(SECONDARY))
        .child(text)
}

impl Render for PhoneLink {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.store.read(cx).code_link().clone();
        let body = div()
            .w(px(280.))
            .min_h(px(280.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(14.));
        let body = match state {
            CodeLink::Idle => body.child(self.render_form(cx)),
            CodeLink::Requesting => body.child(note("Getting a code…")),
            CodeLink::Failed(problem) => body.child(note(problem)).child(self.render_form(cx)),
            CodeLink::Shown(code) => {
                let shown: SharedString = match (code.get(..4), code.get(4..)) {
                    (Some(first), Some(rest)) => format!("{first}-{rest}").into(),
                    _ => code.clone(),
                };
                body.child(note("Type this code on your phone.")).child(
                    div()
                        .id("link-code")
                        .role(Role::Status)
                        .aria_label(format!("Linking code {shown}"))
                        .text_size(text_px(34.))
                        .line_height(text_px(42.))
                        .font_weight(FontWeight(650.))
                        .child(shown),
                )
            }
        };
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .child(body)
            .child(
                text_button("use-qr-code", "Use QR code", false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PhoneLinkClosed))),
            )
    }
}

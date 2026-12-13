use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::model::{ChatId, Media};
use crate::palette::px;
use crate::palette::*;
use crate::places::{Place, PlaceProblem, parse_place};
use crate::store::Store;
use crate::ui::attach::{CardClosed, SheetText, card_field, card_sheet};

pub struct LocationSheet {
    store: Entity<Store>,
    chat: ChatId,
    text: Entity<InputState>,
    place: Result<Place, PlaceProblem>,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<CardClosed> for LocationSheet {}

impl LocationSheet {
    pub fn new(store: Entity<Store>, chat: ChatId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("Coordinates or a map link"));
        let subscription = cx.subscribe(&text, |this, text, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.place = parse_place(&text.read(cx).value());
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.send(cx),
            _ => {}
        });
        text.update(cx, |state, cx| state.focus(window, cx));
        Self {
            store,
            chat,
            text,
            place: Err(PlaceProblem::Unreadable),
            focus: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let Ok(Place { lat, lng }) = self.place else {
            return;
        };
        let chat = self.chat.clone();
        self.store.update(cx, |store, cx| store.send_card(&chat, Media::Location { lat, lng }, cx));
        cx.emit(CardClosed { sent: true });
    }
}

impl Render for LocationSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let note: SharedString = match self.place {
            Ok(Place { lat, lng }) => format!("Latitude {lat:.5}, longitude {lng:.5}").into(),
            Err(problem) => problem.message().into(),
        };
        let body = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .child(card_field(&self.text))
            .child(
                div()
                    .id("location-note")
                    .role(Role::Status)
                    .aria_label(note.clone())
                    .px(px(4.))
                    .min_h(text_px(58.5))
                    .text_color(themed_rgb(SECONDARY))
                    .child(note),
            )
            .into_any_element();
        let text = SheetText {
            title: "Send a location",
            note: SharedString::default(),
            send: "Send location",
            ready: self.place.is_ok(),
        };
        card_sheet(text, &self.focus, body, Self::send, cx)
    }
}

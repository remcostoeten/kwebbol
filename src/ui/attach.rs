use gpui_kit::component::FocusTrapElement;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;

use crate::palette::px;
use crate::palette::*;
use crate::ui::parts::{icon, pressable, text_button};

const CHOICES: [(AttachChoice, &str, &str); 4] = [
    (AttachChoice::File, "doc", "File"),
    (AttachChoice::Poll, "poll", "Poll"),
    (AttachChoice::Contact, "contact", "Contact"),
    (AttachChoice::Location, "place", "Location"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttachChoice {
    File,
    Poll,
    Contact,
    Location,
}

pub enum AttachEvent {
    Picked(AttachChoice),
    Closed,
}

pub struct AttachMenu {
    items: [FocusHandle; 4],
    focus: FocusHandle,
}

impl EventEmitter<AttachEvent> for AttachMenu {}

impl AttachMenu {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            items: std::array::from_fn(|_| cx.focus_handle()),
            focus: cx.focus_handle(),
        }
    }

    pub fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.items[0].focus(window, cx);
    }

    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let step = match event.keystroke.key.as_str() {
            "down" => 1,
            "up" => self.items.len() - 1,
            _ => return,
        };
        let next = match self.items.iter().position(|item| item.is_focused(window)) {
            Some(at) => (at + step) % self.items.len(),
            None => 0,
        };
        self.items[next].focus(window, cx);
        cx.stop_propagation();
    }
}

impl Render for AttachMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("attach-menu")
            .role(Role::Menu)
            .aria_label("Attach")
            .tab_group()
            .absolute()
            .bottom(relative(1.))
            .left(px(0.))
            .mb(px(8.))
            .w(px(180.))
            .occlude()
            .p(px(4.))
            .rounded(px(10.))
            .bg(themed_rgb(MENU))
            .border_1()
            .border_color(themed_rgb(MENU_LINE))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(AttachEvent::Closed)))
            .on_key_down(cx.listener(Self::on_key))
            .children(CHOICES.into_iter().zip(&self.items).enumerate().map(|(ix, ((choice, glyph, label), focus))| {
                pressable(div().id(("attach-choice", ix)), Role::MenuItem, label)
                    .track_focus(focus)
                    .w_full()
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .hover(|style| style.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG)))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(AttachEvent::Picked(choice))))
                    .child(icon(glyph, 17., SECONDARY))
                    .child(label)
            }))
            .focus_trap("attach-trap", &self.focus)
    }
}

pub struct CardClosed {
    pub sent: bool,
}

pub struct SheetText {
    pub title: &'static str,
    pub note: SharedString,
    pub send: &'static str,
    pub ready: bool,
}

/**
 * @name card_sheet
 * @description The frame of the sheets that make a poll, contact or location, with a note, Cancel and a button that sends.
 *
 * @example
 * card_sheet(text, &self.focus, body, Self::send, cx)
 */
pub fn card_sheet<T: EventEmitter<CardClosed>>(
    text: SheetText,
    focus: &FocusHandle,
    body: AnyElement,
    send: fn(&mut T, &mut Context<T>),
    cx: &mut Context<T>,
) -> AnyElement {
    div()
        .id("card-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x000000b0))
        .flex()
        .justify_center()
        .items_start()
        .pt(px(60.))
        .pb(px(20.))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(CardClosed { sent: false })))
        .child(
            div()
                .id("card-sheet")
                .role(Role::Dialog)
                .aria_label(text.title)
                .tab_group()
                .w(px(440.))
                .max_h_full()
                .p(px(16.))
                .rounded(px(14.))
                .bg(themed_rgb(SHEET))
                .border_1()
                .border_color(themed_rgb(MENU_LINE))
                .on_click(|_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().flex_none().text_size(text_px(18.)).font_weight(FontWeight(650.)).px(px(4.)).child(text.title))
                .child(body)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .min_h(text_px(44.))
                        .child(
                            div()
                                .id("card-note")
                                .role(Role::Status)
                                .aria_label(text.note.clone())
                                .flex_1()
                                .min_w(px(0.))
                                .px(px(4.))
                                .text_size(text_px(12.5))
                                .text_color(themed_rgb(SECONDARY))
                                .child(text.note),
                        )
                        .child(
                            text_button("card-cancel", "Cancel", false)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(CardClosed { sent: false }))),
                        )
                        .child(
                            text_button("card-send", text.send, text.ready)
                                .on_click(cx.listener(move |this, _, _, cx| send(this, cx))),
                        ),
                )
                .focus_trap("card-trap", focus),
        )
        .into_any_element()
}

/**
 * @name card_field
 * @description A text field in one of the sheets.
 *
 * @example
 * card_field(&self.question)
 */
pub fn card_field(input: &Entity<InputState>) -> Div {
    div()
        .flex_none()
        .h(px(38.))
        .px(px(10.))
        .rounded(px(8.))
        .bg(themed_rgb(FIELD))
        .flex()
        .items_center()
        .child(div().flex_1().min_w(px(0.)).child(Input::new(input).appearance(false)))
}

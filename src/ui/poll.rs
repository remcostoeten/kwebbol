use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::cards::{FEWEST_OPTIONS, MOST_OPTIONS, PollProblem, new_poll};
use crate::model::{ChatId, Media, PollInfo};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::attach::{CardClosed, SheetText, card_field, card_sheet};
use crate::ui::parts::pressable;

pub struct PollSheet {
    store: Entity<Store>,
    chat: ChatId,
    question: Entity<InputState>,
    options: Vec<Entity<InputState>>,
    multiple: bool,
    tried: bool,
    scroll: ScrollHandle,
    focus: FocusHandle,
    subscriptions: Vec<Subscription>,
}

impl EventEmitter<CardClosed> for PollSheet {}

impl PollSheet {
    pub fn new(store: Entity<Store>, chat: ChatId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let question = cx.new(|cx| InputState::new(window, cx).placeholder("Ask a question"));
        let events = cx.subscribe_in(&question, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { secondary: true, .. } => this.send(cx),
            InputEvent::PressEnter { .. } => this.focus_option(0, window, cx),
            _ => {}
        });
        question.update(cx, |state, cx| state.focus(window, cx));
        let mut sheet = Self {
            store,
            chat,
            question,
            options: Vec::new(),
            multiple: false,
            tried: false,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            subscriptions: vec![events],
        };
        for _ in 0..FEWEST_OPTIONS {
            sheet.add_option(window, cx);
        }
        sheet
    }

    fn add_option(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.options.len();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(format!("Option {}", ix + 1)));
        let events = cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let typed = !input.read(cx).value().trim().is_empty();
                if typed && ix + 1 == this.options.len() && ix + 1 < MOST_OPTIONS {
                    this.add_option(window, cx);
                    this.scroll.scroll_to_item(ix + 1);
                }
                cx.notify();
            }
            InputEvent::PressEnter { secondary: true, .. } => this.send(cx),
            InputEvent::PressEnter { .. } => this.focus_option(ix + 1, window, cx),
            InputEvent::Focus => {
                this.scroll.scroll_to_item(ix);
                cx.notify();
            }
            _ => {}
        });
        self.options.push(input);
        self.subscriptions.push(events);
    }

    fn focus_option(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.options.get(ix) {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    fn poll(&self, cx: &App) -> Result<PollInfo, PollProblem> {
        let question = self.question.read(cx).value();
        let options: Vec<String> = self.options.iter().map(|input| input.read(cx).value().to_string()).collect();
        new_poll(&question, &options, self.multiple)
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        match self.poll(cx) {
            Ok(poll) => {
                let chat = self.chat.clone();
                self.store.update(cx, |store, cx| store.send_card(&chat, Media::Poll(poll), cx));
                cx.emit(CardClosed { sent: true });
            }
            Err(_) => {
                self.tried = true;
                cx.notify();
            }
        }
    }

    fn render_multiple(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.multiple;
        pressable(div().id("poll-multiple"), Role::Switch, "Allow several answers")
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|style| style.bg(themed_rgb(HOVER)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.multiple = !this.multiple;
                cx.notify();
            }))
            .child("Allow several answers")
            .child(
                div()
                    .flex_none()
                    .w(px(36.))
                    .h(px(20.))
                    .rounded(px(10.))
                    .p(px(2.))
                    .flex()
                    .when(on, |el| el.justify_end())
                    .bg(themed_rgb(if on { ACCENT } else { FILE_ICON }))
                    .child(
                        div()
                            .size(px(16.))
                            .rounded_full()
                            .bg(themed_rgb(if on { ON_ACCENT } else { tertiary() })),
                    ),
            )
    }
}

impl Render for PollSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let poll = self.poll(cx);
        let note = match &poll {
            Err(problem) if self.tried || matches!(problem, PollProblem::Duplicate(_)) => problem.message(),
            _ => String::new(),
        };
        let body = div()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .gap(px(8.))
            .child(card_field(&self.question))
            .child(
                div()
                    .id("poll-options")
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .min_h(px(0.))
                    .max_h(px(304.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(self.options.iter().map(card_field)),
            )
            .child(self.render_multiple(cx))
            .into_any_element();
        let text = SheetText {
            title: "New poll",
            note: note.into(),
            send: "Send poll",
            ready: poll.is_ok(),
        };
        card_sheet(text, &self.focus, body, Self::send, cx)
    }
}

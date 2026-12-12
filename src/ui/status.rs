use gpui_kit::component::FocusTrapElement;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::{StatusPost, initials, phone_label, tint_for};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::parts::{avatar, pressable, text_button};

const MAX_CHARACTERS: usize = 700;
const SHOW_COUNT_FROM: usize = 600;

pub struct StatusClosed;

pub struct StatusComposer {
    store: Entity<Store>,
    text: Entity<TextareaState>,
    search: Entity<InputState>,
    chosen: Vec<String>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StatusClosed> for StatusComposer {}

impl StatusComposer {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| TextareaState::new(window, cx).placeholder("What do you want to share?").auto_grow(3, 8));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search contacts"));
        let subscriptions = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe(&text, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        store.update(cx, |store, cx| store.reset_status_post(cx));
        text.update(cx, |state, cx| state.focus(window, cx));
        Self {
            store,
            text,
            search,
            chosen: Vec::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn toggle(&mut self, jid: &str, cx: &mut Context<Self>) {
        match self.chosen.iter().position(|chosen| chosen == jid) {
            Some(at) => {
                self.chosen.remove(at);
            }
            None => self.chosen.push(jid.to_string()),
        }
        cx.notify();
    }

    fn post(&mut self, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value().trim().to_string();
        if text.is_empty() || text.chars().count() > MAX_CHARACTERS || self.chosen.is_empty() {
            return;
        }
        let recipients = self.chosen.clone();
        self.store.update(cx, |store, cx| store.post_status(text, recipients, cx));
    }

    fn render_posted(&self, people: usize, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("status-posted")
            .role(Role::Alert)
            .aria_label("Status posted")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .px(px(4.))
            .py(px(8.))
            .child(format!("Posted to {}. It disappears after 24 hours.", people_label(people)))
            .child(text_button("status-done", "Done", true).on_click(cx.listener(|_, _, _, cx| cx.emit(StatusClosed))))
            .into_any_element()
    }

    fn render_contacts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_string();
        let contacts = self.store.read(cx).contacts(&query);
        div()
            .id("status-contacts")
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_h(px(0.))
            .max_h(px(260.))
            .overflow_y_scroll()
            .when(contacts.is_empty(), |el| {
                el.child(div().px(px(10.)).py(px(12.)).text_color(themed_rgb(tertiary())).child("No matching contacts"))
            })
            .children(contacts.into_iter().enumerate().map(|(ix, (jid, name))| {
                let number = phone_label(&jid);
                let label = if name.is_empty() { number.clone() } else { name };
                let on = self.chosen.contains(&jid);
                let target = jid.clone();
                pressable(div().id(("status-contact", ix)), Role::CheckBox, label.clone())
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
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&target, cx)))
                    .child(avatar(initials(&label), tint_for(&jid), 30.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(label))
                            .child(div().text_size(text_px(12.)).text_color(themed_rgb(tertiary())).child(number)),
                    )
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

fn people_label(people: usize) -> String {
    if people == 1 { "1 person".to_string() } else { format!("{people} people") }
}

impl Render for StatusComposer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let post = self.store.read(cx).status_post().clone();
        let length = self.text.read(cx).value().trim().chars().count();
        let ready = length > 0 && length <= MAX_CHARACTERS && !self.chosen.is_empty() && post != StatusPost::Sending;
        let body = match &post {
            StatusPost::Posted(people) => self.render_posted(*people, cx),
            _ => div()
                .flex()
                .flex_col()
                .min_h(px(0.))
                .gap(px(8.))
                .child(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(themed_rgb(FIELD))
                        .child(Textarea::new(&self.text).appearance(false).text_size(text_px(14.)).line_height(text_px(21.))),
                )
                .when(length >= SHOW_COUNT_FROM, |el| {
                    el.child(
                        div()
                            .px(px(4.))
                            .text_size(text_px(12.))
                            .text_color(themed_rgb(if length > MAX_CHARACTERS { STRONG } else { tertiary() }))
                            .child(format!("{length} of {MAX_CHARACTERS} characters")),
                    )
                })
                .child(
                    div()
                        .px(px(4.))
                        .text_size(text_px(12.5))
                        .text_color(themed_rgb(tertiary()))
                        .child("Only the people you pick here can see this status."),
                )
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
                .child(self.render_contacts(cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .pt(px(4.))
                        .when_some(
                            match &post {
                                StatusPost::Failed(error) => Some(error.clone()),
                                _ => None,
                            },
                            |el, error| {
                                el.child(
                                    div()
                                        .id("status-error")
                                        .role(Role::Alert)
                                        .aria_label(format!("Could not post the status: {error}"))
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(text_px(12.5))
                                        .child(format!("Could not post: {error}")),
                                )
                            },
                        )
                        .child(
                            text_button("status-cancel", "Cancel", false)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(StatusClosed))),
                        )
                        .child(
                            text_button(
                                "status-post",
                                if post == StatusPost::Sending {
                                    "Posting…".to_string()
                                } else if self.chosen.is_empty() {
                                    "Pick people to post".to_string()
                                } else {
                                    format!("Post to {}", people_label(self.chosen.len()))
                                },
                                ready,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.post(cx))),
                        ),
                )
                .into_any_element(),
        };
        div()
            .id("status-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000b0))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(StatusClosed)))
            .child(
                div()
                    .id("status-sheet")
                    .role(Role::Dialog)
                    .aria_label("New status")
                    .tab_group()
                    .w(px(480.))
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
                    .child(div().text_size(text_px(18.)).font_weight(FontWeight(650.)).px(px(4.)).child("New status"))
                    .child(body)
                    .focus_trap("status-trap", &self.focus),
            )
    }
}

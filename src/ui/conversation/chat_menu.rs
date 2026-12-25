use gpui_kit::component::FocusTrapElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Conversation, Menu, menu_panel};
use crate::model::timer_label;
use crate::mute::{MuteFor, until_label};
use crate::palette::px;
use crate::palette::*;
use crate::store::Report;
use crate::ui::parts::{icon, pressable, text_button};

const TIMERS: [u32; 4] = [0, 86_400, 604_800, 7_776_000];
const MENU_TOP: f32 = 60.;
const MENU_MARGIN: f32 = 120.;
const MOST_FOCUS_STEPS: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Main,
    Mute,
    Timer,
    Report,
    Clear,
    Delete,
}

pub(super) struct ChatMenu {
    page: Page,
    left: Page,
    also_block: bool,
    pub(super) first: FocusHandle,
    opener: FocusHandle,
    panel: FocusHandle,
    opened_from: Option<FocusHandle>,
}

impl ChatMenu {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            page: Page::Main,
            left: Page::Main,
            also_block: false,
            first: cx.focus_handle().tab_stop(true).tab_index(0),
            opener: cx.focus_handle().tab_stop(true).tab_index(0),
            panel: cx.focus_handle(),
            opened_from: None,
        }
    }
}

impl Conversation {
    pub(super) fn toggle_chat_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(Menu::More, cx);
        if self.menu != Some(Menu::More) {
            return;
        }
        self.chat_menu.page = Page::Main;
        self.chat_menu.left = Page::Main;
        self.chat_menu.opened_from = window.focused(cx);
        self.chat_menu.first.focus(window, cx);
        self.store.read(cx).check_timer();
    }

    pub(super) fn finish_chat_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        match self.chat_menu.opened_from.take() {
            Some(handle) => handle.focus(window, cx),
            None => self.focus_composer(window, cx),
        }
    }

    /**
     * @name leave_chat_menu
     * @description Goes back one level in the chat menu, or closes it. Returns whether it was open.
     *
     * @example
     * if conversation.leave_chat_menu(window, cx) { return; }
     */
    pub fn leave_chat_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu != Some(Menu::More) {
            return false;
        }
        if self.chat_menu.page == Page::Main {
            self.finish_chat_menu(window, cx);
        } else {
            self.show_menu_page(Page::Main, window, cx);
        }
        true
    }

    fn show_menu_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if page == Page::Main {
            self.chat_menu.left = self.chat_menu.page;
            self.chat_menu.opener.focus(window, cx);
        } else {
            self.chat_menu.first.focus(window, cx);
        }
        if page == Page::Report {
            self.chat_menu.also_block = false;
            self.store.update(cx, |store, _| store.forget_report());
        }
        self.chat_menu.page = page;
        cx.notify();
    }

    fn on_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "down" => self.step_menu(true, window, cx),
            "up" => self.step_menu(false, window, cx),
            "left" if self.chat_menu.page != Page::Main => {
                self.show_menu_page(Page::Main, window, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn step_menu(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        for _ in 0..MOST_FOCUS_STEPS {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            if self.chat_menu.panel.contains_focused(window, cx) {
                return;
            }
        }
    }

    pub(super) fn render_chat_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.chat_menu.page {
            Page::Main => self.more_menu(window, cx),
            Page::Mute => self.mute_page(window, cx),
            Page::Timer => self.timer_page(window, cx),
            Page::Report => self.report_page(window, cx),
            Page::Clear | Page::Delete => self.removal_page(window, cx),
        }
    }

    pub(super) fn show_panel(&self, panel: Stateful<Div>) -> AnyElement {
        deferred(panel.focus_trap("chat-menu-trap", &self.chat_menu.panel))
            .with_priority(1)
            .into_any_element()
    }

    pub(super) fn chat_menu_panel(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        menu_panel(cx)
            .top(px(MENU_TOP))
            .right(px(16.))
            .w(px(288.))
            .max_h(window.viewport_size().height - px(MENU_MARGIN))
            .overflow_y_scroll()
            .on_key_down(cx.listener(Self::on_menu_key))
    }

    pub(super) fn mute_item(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (muted, until) = self
            .store
            .read(cx)
            .current()
            .map(|chat| (chat.muted, chat.muted_until))
            .unwrap_or_default();
        if !muted {
            return self.page_item("mute", "mute", "Mute notifications", None, Page::Mute, cx);
        }
        let now = chrono::Local::now().timestamp();
        let note = until.map_or_else(|| "Always".to_string(), |until| until_label(until, now));
        menu_row("unmute", "mute", "Unmute", Some(note.into())).on_click(cx.listener(
            |this, _, window, cx| {
                this.store.update(cx, |store, cx| store.mute(None, cx));
                this.finish_chat_menu(window, cx);
            },
        ))
    }

    pub(super) fn timer_item(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let timer = self
            .store
            .read(cx)
            .current()
            .map(|chat| chat.timer)
            .unwrap_or_default();
        self.page_item(
            "timer",
            "clock",
            "Disappearing messages",
            Some(timer_choice(timer)),
            Page::Timer,
            cx,
        )
    }

    pub(super) fn person_items(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let store = self.store.read(cx);
        if store.current().is_none_or(|chat| chat.group) {
            return Vec::new();
        }
        let blocked = store.blocked();
        let label = if blocked {
            "Unblock this person"
        } else {
            "Block this person"
        };
        vec![
            menu_row("block", "block", label, None).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.store
                        .update(cx, |store, cx| store.set_blocked(!blocked, cx));
                    this.finish_chat_menu(window, cx);
                },
            )),
            self.page_item(
                "report",
                "flag",
                "Report this person",
                None,
                Page::Report,
                cx,
            ),
        ]
    }

    pub(super) fn removal_items(&self, cx: &mut Context<Self>) -> [Stateful<Div>; 2] {
        [
            self.page_item("clear-chat", "close", "Clear chat", None, Page::Clear, cx),
            self.page_item(
                "delete-chat",
                "trash",
                "Delete chat",
                None,
                Page::Delete,
                cx,
            ),
        ]
    }

    fn page_item(
        &self,
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        note: Option<SharedString>,
        page: Page,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        menu_row(id, glyph, label, note)
            .child(icon("next", 13., tertiary()))
            .on_click(cx.listener(move |this, _, window, cx| this.show_menu_page(page, window, cx)))
            .when(self.chat_menu.left == page, |el| {
                el.track_focus(&self.chat_menu.opener)
            })
    }

    fn back_item(&self, title: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        pressable(
            div().id("menu-back"),
            Role::MenuItem,
            format!("{title}, back to the chat menu"),
        )
        .w_full()
        .min_h(px(32.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .hover(|style| {
            style
                .bg(themed_rgb(MENU_HOVER))
                .text_color(themed_rgb(STRONG))
        })
        .on_click(cx.listener(|this, _, window, cx| this.show_menu_page(Page::Main, window, cx)))
        .child(icon("back", 17., SECONDARY))
        .child(title)
    }

    fn mute_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let back = self.back_item("Mute notifications", cx);
        let choices: Vec<_> = MuteFor::ALL
            .into_iter()
            .enumerate()
            .map(|(ix, choice)| {
                choice_row(("mute-for", ix), choice.label(), None)
                    .when(ix == 0, |el| el.track_focus(&self.chat_menu.first))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.store
                            .update(cx, |store, cx| store.mute(Some(choice), cx));
                        this.finish_chat_menu(window, cx);
                    }))
            })
            .collect();
        self.show_panel(
            self.chat_menu_panel(window, cx)
                .child(back)
                .children(choices),
        )
    }

    fn timer_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let back = self.back_item("Disappearing messages", cx);
        let store = self.store.read(cx);
        if store.timer_locked() {
            return self.show_panel(
                self.chat_menu_panel(window, cx)
                    .child(back.track_focus(&self.chat_menu.first))
                    .child(explanation("Only admins can change this in this group.")),
            );
        }
        let current = store.current().map(|chat| chat.timer);
        let choices: Vec<_> = TIMERS
            .into_iter()
            .enumerate()
            .map(|(ix, seconds)| {
                choice_row(
                    ("timer-for", ix),
                    timer_choice(seconds),
                    Some(current == Some(seconds)),
                )
                .when(ix == 0, |el| el.track_focus(&self.chat_menu.first))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.store
                        .update(cx, |store, cx| store.set_timer(seconds, cx));
                    this.finish_chat_menu(window, cx);
                }))
            })
            .collect();
        self.show_panel(
            self.chat_menu_panel(window, cx)
                .child(back)
                .children(choices)
                .child(explanation(
                    "New messages disappear for everyone in this chat after this time.",
                )),
        )
    }

    fn report_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let back = self.back_item("Report this person", cx);
        let store = self.store.read(cx);
        let blocked = store.blocked();
        if let Some(report) = store.person_report() {
            let status = match (report, blocked) {
                (Report::Sending, _) => "Sending the report…",
                (Report::Sent, true) => "WhatsApp received the report. This person is blocked.",
                (Report::Sent, false) => "WhatsApp received the report.",
            };
            return self.show_panel(
                self.chat_menu_panel(window, cx)
                    .child(back.track_focus(&self.chat_menu.first))
                    .child(
                        explanation(status)
                            .id("report-status")
                            .role(Role::Status)
                            .aria_label(status),
                    ),
            );
        }
        let also_block = self.chat_menu.also_block && !blocked;
        let block = (!blocked).then(|| {
            choice_row("report-block", "Also block this person", Some(also_block))
                .role(Role::MenuItemCheckBox)
                .track_focus(&self.chat_menu.first)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.chat_menu.also_block = !this.chat_menu.also_block;
                    cx.notify();
                }))
        });
        let label = if also_block {
            "Report and block"
        } else {
            "Send report"
        };
        let send = text_button("report-send", label, true)
            .when(blocked, |el| el.track_focus(&self.chat_menu.first))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.store
                    .update(cx, |store, cx| store.report_person(also_block, cx));
                this.chat_menu.first.focus(window, cx);
            }));
        self.show_panel(
            self.chat_menu_panel(window, cx)
                .child(back)
                .child(explanation(
                    "WhatsApp gets this person's phone number, and which message they sent you last and when. It does not get the text. They are not told about the report.",
                ))
                .children(block)
                .child(div().flex().justify_end().p(px(6.)).child(send)),
        )
    }

    fn removal_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let delete = self.chat_menu.page == Page::Delete;
        let (title, note) = if delete {
            (
                "Delete chat",
                "Removes this chat and its messages here and on your phone.",
            )
        } else {
            (
                "Clear chat",
                "Removes the messages here and on your phone. The chat and your starred messages stay.",
            )
        };
        let back = self.back_item(title, cx).track_focus(&self.chat_menu.first);
        let confirm = text_button("chat-removal", title, true).on_click(cx.listener(
            move |this, _, window, cx| {
                this.store.update(cx, |store, cx| {
                    if delete {
                        store.delete_chat(cx);
                    } else {
                        store.clear_chat(cx);
                    }
                });
                this.finish_chat_menu(window, cx);
                if delete {
                    this.focus.focus(window, cx);
                }
            },
        ));
        self.show_panel(
            self.chat_menu_panel(window, cx)
                .child(back)
                .child(explanation(note))
                .child(div().flex().justify_end().p(px(6.)).child(confirm)),
        )
    }

    pub(super) fn render_blocked(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.store.read(cx).blocked() {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mb(px(6.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(themed_rgb(BAND))
                .child(icon("block", 17., SECONDARY))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(text_px(12.5))
                        .child("You blocked this person. You do not receive their messages."),
                )
                .child(
                    text_button("unblock", "Unblock", false)
                        .aria_label("Unblock this person")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.store
                                .update(cx, |store, cx| store.set_blocked(false, cx));
                            this.focus_composer(window, cx);
                        })),
                )
                .into_any_element(),
        )
    }
}

fn timer_choice(seconds: u32) -> SharedString {
    if seconds == 0 {
        "Off".into()
    } else {
        timer_label(seconds).into()
    }
}

fn explanation(text: &'static str) -> Div {
    div()
        .px(px(10.))
        .py(px(6.))
        .text_size(text_px(12.5))
        .line_height(text_px(18.))
        .text_color(themed_rgb(SECONDARY))
        .child(text)
}

fn menu_row(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    note: Option<SharedString>,
) -> Stateful<Div> {
    let spoken = match &note {
        Some(note) => format!("{label}, {note}"),
        None => label.to_string(),
    };
    pressable(div().id(id), Role::MenuItem, spoken)
        .w_full()
        .min_h(px(32.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(themed_rgb(MENU_HOVER))
                .text_color(themed_rgb(STRONG))
        })
        .child(icon(glyph, 17., SECONDARY))
        .child(div().flex_1().min_w(px(0.)).truncate().child(label))
        .children(note.map(|note| {
            div()
                .flex_none()
                .text_size(text_px(12.))
                .text_color(themed_rgb(tertiary()))
                .child(note)
        }))
}

fn choice_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: Option<bool>,
) -> Stateful<Div> {
    let label = label.into();
    let role = if on.is_some() {
        Role::MenuItemRadio
    } else {
        Role::MenuItem
    };
    pressable(div().id(id), role, label.clone())
        .w_full()
        .min_h(px(32.))
        .px(px(10.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(themed_rgb(MENU_HOVER))
                .text_color(themed_rgb(STRONG))
        })
        .when_some(on, |el, on| {
            el.aria_toggled(if on { Toggled::True } else { Toggled::False })
                .child(
                    div()
                        .size(px(8.))
                        .flex_none()
                        .rounded_full()
                        .bg(themed_rgb(if on { ACCENT } else { FILE_ICON })),
                )
        })
        .child(div().flex_1().min_w(px(0.)).child(label))
}

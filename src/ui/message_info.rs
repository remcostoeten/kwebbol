use std::ops::Range;

use gpui_kit::component::FocusTrapElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::{Delivery, MessageId, initials, local_time, tint_for, today};
use crate::palette::px;
use crate::palette::*;
use crate::receipts::{Recipient, sort_recipients};
use crate::store::Store;
use crate::ui::attach::CardClosed;
use crate::ui::message_search::found_time;
use crate::ui::page::scroll_with_arrows;
use crate::ui::parts::{avatar, text_button};

const ROW: f32 = 44.;
const SHOWN_ROWS: usize = 8;

enum Line {
    Title(SharedString),
    Person {
        jid: String,
        name: SharedString,
        time: SharedString,
        detail: SharedString,
    },
}

pub struct MessageInfoSheet {
    store: Entity<Store>,
    preview: SharedString,
    lines: Vec<Line>,
    note: Option<&'static str>,
    revision: u64,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<CardClosed> for MessageInfoSheet {}

impl MessageInfoSheet {
    pub fn new(
        store: Entity<Store>,
        message: MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&store, |this, _, cx| this.follow(cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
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
        store.update(cx, |store, cx| store.load_recipients(message, cx));
        Self {
            store,
            preview,
            lines: Vec::new(),
            note: Some("Loading…"),
            revision: 0,
            scroll: UniformListScrollHandle::new(),
            focus,
            _subscription: subscription,
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let Some(list) = store
            .recipients()
            .filter(|list| list.revision != self.revision)
        else {
            return;
        };
        let Some(chat) = store.chat(&list.chat) else {
            return;
        };
        let delivery = chat
            .messages
            .iter()
            .find(|m| {
                m.wire_id
                    .as_ref()
                    .is_some_and(|wire| wire.as_ref() == list.wire_id.as_str())
            })
            .map_or(Delivery::Sent, |m| m.delivery);
        let group = chat.group;
        let mut people = list.people.clone();
        if !group && people.is_empty() {
            people.push(Recipient {
                jid: chat.id.to_string(),
                name: chat.name.to_string(),
                delivered_at: 0,
                read_at: 0,
            });
        }
        let empty = if list.asking {
            "Loading…"
        } else if list.failed {
            "Could not load the group members. Check your connection."
        } else {
            "No one else is in this group."
        };
        let revision = list.revision;
        (self.lines, self.note) = match sort_recipients(people, delivery, group) {
            None => (
                Vec::new(),
                Some("Who received and read this message was not kept."),
            ),
            Some(sorted) => {
                let mut lines = Vec::new();
                let read = if group { "Read by" } else { "Read" };
                let delivered = if group { "Delivered to" } else { "Delivered" };
                add_section(&mut lines, read, sorted.read, |person| person.read_at);
                add_section(&mut lines, delivered, sorted.delivered, |person| {
                    person.delivered_at
                });
                add_section(&mut lines, "Not received yet", sorted.waiting, |_| 0);
                let note = lines.is_empty().then_some(empty);
                (lines, note)
            }
        };
        self.revision = revision;
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if scroll_with_arrows(&self.scroll.0.borrow().base_handle, event) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn render_lines(&self, range: Range<usize>) -> Vec<AnyElement> {
        range
            .filter_map(|ix| self.lines.get(ix).map(|line| render_line(ix, line)))
            .collect()
    }
}

fn add_section(
    lines: &mut Vec<Line>,
    title: &'static str,
    people: Vec<Recipient>,
    at: fn(&Recipient) -> i64,
) {
    if people.is_empty() {
        return;
    }
    lines.push(Line::Title(format!("{title} ({})", people.len()).into()));
    lines.extend(people.into_iter().map(|person| {
        let shown = at(&person);
        let earlier = person.delivered_at > 0 && person.delivered_at != shown;
        Line::Person {
            time: moment(shown),
            detail: if earlier {
                format!("Delivered {}", moment(person.delivered_at)).into()
            } else {
                SharedString::default()
            },
            name: person.name.into(),
            jid: person.jid,
        }
    }));
}

fn moment(seconds: i64) -> SharedString {
    if seconds <= 0 {
        return SharedString::default();
    }
    let at = local_time(seconds);
    if at.date() == today() {
        found_time(at)
    } else {
        format!("{} {}", found_time(at), at.format("%H:%M")).into()
    }
}

fn render_line(ix: usize, line: &Line) -> AnyElement {
    let row = div()
        .id(("message-info-line", ix))
        .h(text_px(ROW))
        .w_full()
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(12.));
    match line {
        Line::Title(title) => row
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(title.clone())
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(themed_rgb(SECONDARY))
            .child(title.clone())
            .into_any_element(),
        Line::Person {
            jid,
            name,
            time,
            detail,
        } => row
            .role(Role::ListItem)
            .aria_label(SharedString::from(format!("{name} {time} {detail}")))
            .child(avatar(initials(name), tint_for(jid), 30.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name.clone()),
                    )
                    .when(!detail.is_empty(), |el| {
                        el.child(
                            div()
                                .truncate()
                                .text_size(text_px(11.5))
                                .text_color(themed_rgb(tertiary()))
                                .child(detail.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(text_px(12.5))
                    .text_color(themed_rgb(SECONDARY))
                    .child(time.clone()),
            )
            .into_any_element(),
    }
}

impl Render for MessageInfoSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.lines.len();
        div()
            .id("message-info-backdrop")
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
                    .id("message-info-sheet")
                    .role(Role::Dialog)
                    .aria_label("Message info")
                    .tab_group()
                    .w(px(440.))
                    .max_h_full()
                    .p(px(16.))
                    .rounded(px(14.))
                    .bg(themed_rgb(SHEET))
                    .border_1()
                    .border_color(themed_rgb(MENU_LINE))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(Self::on_key))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(text_px(18.))
                            .font_weight(FontWeight(650.))
                            .px(px(4.))
                            .child("Message info"),
                    )
                    .when(!self.preview.is_empty(), |el| {
                        el.child(
                            div()
                                .flex_none()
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
                    .when(count > 0, |el| {
                        el.child(
                            div()
                                .h(text_px(ROW * count.min(SHOWN_ROWS) as f32))
                                .min_h(px(0.))
                                .child(
                                    uniform_list(
                                        "message-info-lines",
                                        count,
                                        cx.processor(|this, range: Range<usize>, _, _| {
                                            this.render_lines(range)
                                        }),
                                    )
                                    .track_scroll(&self.scroll)
                                    .size_full(),
                                ),
                        )
                    })
                    .when_some(self.note, |el, note| {
                        el.child(
                            div()
                                .id("message-info-note")
                                .role(Role::Status)
                                .aria_label(note)
                                .flex_none()
                                .px(px(10.))
                                .py(px(8.))
                                .text_color(themed_rgb(tertiary()))
                                .child(note),
                        )
                    })
                    .child(div().flex().flex_none().justify_end().pt(px(4.)).child(
                        text_button("message-info-close", "Close", false).on_click(
                            cx.listener(|_, _, _, cx| cx.emit(CardClosed { sent: false })),
                        ),
                    ))
                    .focus_trap("message-info-trap", &self.focus),
            )
    }
}

use gpui_kit::component::input::{InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::{ChatId, Media, initials, phone_label, tint_for};
use crate::palette::px;
use crate::palette::*;
use crate::store::Store;
use crate::ui::attach::{CardClosed, SheetText, card_field, card_sheet};
use crate::ui::parts::{avatar, empty_colors};

pub struct ContactSheet {
    store: Entity<Store>,
    chat: ChatId,
    search: Entity<InputState>,
    contacts: Vec<(String, String)>,
    contacts_revision: u64,
    selected: usize,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CardClosed> for ContactSheet {}

impl ContactSheet {
    pub fn new(store: Entity<Store>, chat: ChatId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search contacts"));
        let subscriptions = vec![
            cx.observe(&store, |this, store, cx| {
                let revision = store.read(cx).contacts_revision();
                if this.contacts_revision != revision {
                    this.contacts_revision = revision;
                    this.find(cx);
                }
            }),
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.find(cx),
                InputEvent::PressEnter { .. } => this.send(cx),
                _ => {}
            }),
        ];
        search.update(cx, |state, cx| state.focus(window, cx));
        let contacts = store.read(cx).contacts("");
        let contacts_revision = store.read(cx).contacts_revision();
        Self {
            store,
            chat,
            search,
            contacts,
            contacts_revision,
            selected: 0,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value();
        self.contacts = self.store.read(cx).contacts(&query);
        self.select(0, cx);
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix;
        self.scroll.scroll_to_item(ix);
        cx.notify();
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let last = self.contacts.len().saturating_sub(1);
        let next = if down { (self.selected + 1).min(last) } else { self.selected.saturating_sub(1) };
        self.select(next, cx);
        cx.stop_propagation();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let Some((jid, name)) = self.contacts.get(self.selected) else {
            return;
        };
        let number = phone_label(jid);
        let name = if name.is_empty() { number.clone() } else { name.clone() };
        let media = Media::Contact {
            name: name.into(),
            number: number.into(),
        };
        let chat = self.chat.clone();
        self.store.update(cx, |store, cx| store.send_card(&chat, media, cx));
        cx.emit(CardClosed { sent: true });
    }

    fn render_contacts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("contact-choices")
            .role(Role::ListBox)
            .aria_label("Contacts")
            .flex()
            .flex_col()
            .gap(px(2.))
            .h(px(320.))
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .when(self.contacts.is_empty(), |el| {
                el.child(
                    div().py(px(12.)).child(
                        gpui_empty_states::EmptyState::new("contact-empty", "No matching contacts")
                            .description("Search for part of a name or phone number.")
                            .illustration(gpui_empty_states::Illustration::Search)
                            .colors(empty_colors(SHEET))
                            .animated(true),
                    ),
                )
            })
            .children(self.contacts.iter().enumerate().map(|(ix, (jid, name))| {
                let number = phone_label(jid);
                let label = if name.is_empty() { number.clone() } else { name.clone() };
                let selected = ix == self.selected;
                div()
                    .id(("contact-choice", ix))
                    .role(Role::ListBoxOption)
                    .aria_label(label.clone())
                    .aria_description(number.clone())
                    .aria_selected(selected)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(selected, |el| el.bg(themed_rgb(ACTIVE)))
                    .when(!selected, |el| el.hover(|style| style.bg(themed_rgb(HOVER))))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select(ix, cx);
                        this.search.update(cx, |state, cx| state.focus(window, cx));
                    }))
                    .child(avatar(initials(&label), tint_for(jid), 30.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(label))
                            .child(div().text_size(text_px(12.)).text_color(themed_rgb(tertiary())).child(number)),
                    )
            }))
    }
}

impl Render for ContactSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .gap(px(8.))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
            .child(card_field(&self.search))
            .child(self.render_contacts(cx))
            .into_any_element();
        let text = SheetText {
            title: "Send a contact",
            note: SharedString::default(),
            send: "Send contact",
            ready: !self.contacts.is_empty(),
        };
        card_sheet(text, &self.focus, body, Self::send, cx)
    }
}

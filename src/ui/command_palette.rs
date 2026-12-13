use gpui_empty_states::{EmptyState, Illustration};
use gpui_kit::component::FocusTrapElement;
use gpui_kit::component::input::Delete;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::commands::{Command, Situation, find_commands, starts_word};
use crate::db::StoredSearch;
use crate::model::{Chat, ChatId, Filter, initials, phone_label, tint_for};
use crate::palette::px;
use crate::palette::*;
use crate::search::{Query, SearchError, parse};
use crate::searches;
use crate::store::Store;
use crate::ui::message_search::{MessageSearch, found_time, marked};
use crate::ui::parts::{avatar, empty_colors, icon, kbd, pressable};
use crate::ui::search_field::{SearchField, SearchFieldEvent};
use crate::ui::settings::keystroke_label;
use crate::ui::sidebar::chat_picture;

const ROW_HEIGHT: f32 = 38.;
const FOUND_HEIGHT: f32 = 52.;
const RECENT_CHATS: usize = 4;
const CHAT_RESULTS: usize = 6;
const PEOPLE_RESULTS: usize = 4;
const RECENT_SEARCHES: usize = 3;
const LOAD_MORE_WITHIN: usize = 15;
const ERROR_AROUND: usize = 16;

pub enum PaletteEvent {
    Open(ChatId),
    OpenMessage(ChatId, String),
    StartChat(String, String),
    Run(Command),
    Closed,
}

#[derive(Clone, PartialEq)]
enum Row {
    Label(SharedString),
    Note(SharedString),
    Chat(ChatId),
    Person { jid: String, name: String },
    Command(Command),
    Stored { text: String, name: String },
    Found(usize),
}

impl Row {
    fn opens(&self) -> bool {
        !matches!(self, Row::Label(_) | Row::Note(_))
    }
}

pub struct CommandPalette {
    store: Entity<Store>,
    search: Entity<SearchField>,
    messages: Entity<MessageSearch>,
    query: Query,
    error: Option<SearchError>,
    typed: String,
    rows: Vec<Row>,
    cursor: usize,
    list: ListState,
    focus: FocusHandle,
    store_revision: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| SearchField::new(store.clone(), window, cx));
        let messages = cx.new(|_| MessageSearch::new(store.clone()));
        let subscriptions = vec![
            cx.observe(&store, |this, store, cx| {
                let revision = store.read(cx).list_revision();
                if this.store_revision != revision {
                    this.store_revision = revision;
                    this.rebuild(cx);
                    cx.notify();
                }
            }),
            cx.observe(&search, |_, _, cx| cx.notify()),
            cx.observe(&messages, |this, _, cx| {
                this.rebuild(cx);
                cx.notify();
            }),
            cx.subscribe_in(&search, window, |this, search, event: &SearchFieldEvent, window, cx| match event {
                SearchFieldEvent::Changed => this.read_query(cx),
                SearchFieldEvent::Enter => match &this.error {
                    Some(error) => {
                        let wrong = error.at.clone();
                        search.update(cx, |search, cx| search.select(wrong, cx));
                    }
                    None => this.open_row(this.cursor, window, cx),
                },
            }),
        ];
        let list = ListState::new(0, ListAlignment::Top, px(240.));
        let weak = cx.entity().downgrade();
        list.set_scroll_handler(move |event, _, cx| {
            let end = event.visible_range.end;
            weak.update(cx, |this, cx| this.load_more_near(end, cx)).ok();
        });
        Self {
            store,
            search,
            messages,
            query: Query::default(),
            error: None,
            typed: String::new(),
            rows: Vec::new(),
            cursor: 0,
            list,
            focus: cx.focus_handle(),
            store_revision: 0,
            _subscriptions: subscriptions,
        }
    }

    /**
     * @name show
     * @description Puts the cursor in the search field, with the given text or else the last search selected. When the field already has the focus, opens the list of filters.
     *
     * @example
     * palette.show(None, window, cx);
     */
    pub fn show(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            if let Some(text) = text {
                search.set_text(text, window, cx);
            }
            search.focus_all(window, cx);
        });
        self.list.remeasure();
        self.rebuild(cx);
        if self.typed.trim().is_empty() {
            self.select_first();
        }
        cx.notify();
    }

    pub fn save_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.error.is_none() {
            self.search.update(cx, |search, cx| search.start_naming(window, cx));
        }
    }

    pub fn move_cursor(&mut self, down: bool, cx: &mut Context<Self>) {
        let next = if down {
            (self.cursor + 1..self.rows.len()).find(|ix| self.rows[*ix].opens())
        } else {
            (0..self.cursor.min(self.rows.len())).rev().find(|ix| self.rows[*ix].opens())
        };
        let Some(next) = next else {
            return;
        };
        self.cursor = next;
        let first = !self.rows[..next].iter().any(Row::opens);
        self.list.scroll_to_reveal_item(if first { 0 } else { next });
        self.load_more_near(next, cx);
        cx.notify();
    }

    fn select_first(&mut self) {
        self.cursor = self.rows.iter().position(Row::opens).unwrap_or(0);
        self.list.scroll_to(ListOffset::default());
    }

    fn read_query(&mut self, cx: &mut Context<Self>) {
        self.typed = self.search.read(cx).text(cx);
        match parse(&self.typed) {
            Ok(query) => {
                self.query = query;
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
                self.query = Query::default();
            }
        }
        let query = self.query.clone();
        self.messages.update(cx, |messages, cx| messages.run(query, cx));
        self.rebuild(cx);
        self.select_first();
        cx.notify();
    }

    fn load_more_near(&mut self, row: usize, cx: &mut Context<Self>) {
        if row + LOAD_MORE_WITHIN >= self.rows.len() {
            self.messages.update(cx, |messages, cx| messages.load_more(cx));
        }
    }

    fn situation(&self, cx: &App) -> Situation {
        let store = self.store.read(cx);
        let chat = store.current();
        Situation {
            in_chat: chat.is_some(),
            muted: chat.is_some_and(|chat| chat.muted),
            pinned: chat.is_some_and(|chat| chat.pinned),
            archived: chat.is_some_and(|chat| chat.archived),
            collapsed: store.settings().sidebar_collapsed,
            theme: store.settings().theme,
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let rows = if self.error.is_some() { Vec::new() } else { self.find_rows(cx) };
        if rows.len() > self.rows.len() && rows.starts_with(&self.rows) {
            let (shown, top) = (self.rows.len(), self.list.logical_scroll_top());
            self.list.splice(shown..shown, rows.len() - shown);
            self.list.scroll_to(top);
        } else if rows != self.rows {
            let top = self.list.logical_scroll_top();
            self.list.reset(rows.len());
            self.list.scroll_to(top);
        }
        self.rows = rows;
        if !self.rows.get(self.cursor).is_some_and(Row::opens) {
            self.cursor = self.rows.iter().position(Row::opens).unwrap_or(0);
        }
    }

    fn find_rows(&self, cx: &App) -> Vec<Row> {
        let store = self.store.read(cx);
        let typed = self.typed.trim();
        let mut rows = Vec::new();
        if self.query.is_plain() {
            let commands = find_commands(typed, &self.situation(cx)).into_iter().map(Row::Command).collect();
            let stored = |search: &StoredSearch, name: &str| Row::Stored {
                text: search.text.clone(),
                name: name.to_string(),
            };
            let saved = searches::saved(store.searches(), typed)
                .into_iter()
                .map(|search| stored(search, &search.name))
                .collect();
            if typed.is_empty() {
                let current = store.current_id();
                let mut chats = store.visible_chats(Filter::All, "");
                chats.retain(|chat| Some(&chat.id) != current);
                chats.sort_by_key(|chat| std::cmp::Reverse(chat.last().map(|message| message.sent_at)));
                let chats = chats.into_iter().take(RECENT_CHATS).map(|chat| Row::Chat(chat.id.clone())).collect();
                let recent = if store.settings().recent_searches {
                    searches::recent(store.searches(), RECENT_SEARCHES)
                } else {
                    Vec::new()
                };
                add(&mut rows, "Recent chats", chats);
                add(&mut rows, "Recent searches", recent.into_iter().map(|search| stored(search, "")).collect());
                add(&mut rows, "Saved searches", saved);
                add(&mut rows, "Commands", commands);
                return rows;
            }
            let mut chats = store.visible_chats(Filter::All, typed);
            chats.extend(store.visible_chats(Filter::Archived, typed));
            chats.sort_by_key(|chat| !starts_word(&chat.name, typed));
            let chats_first = chats.first().is_some_and(|chat| starts_word(&chat.name, typed));
            let chats = chats.into_iter().take(CHAT_RESULTS).map(|chat| Row::Chat(chat.id.clone())).collect();
            let people = store
                .contacts(typed)
                .into_iter()
                .filter(|(jid, _)| store.chat(jid).is_none())
                .take(PEOPLE_RESULTS)
                .map(|(jid, name)| Row::Person { jid, name })
                .collect();
            if chats_first {
                add(&mut rows, "Chats", chats);
                add(&mut rows, "Commands", commands);
            } else {
                add(&mut rows, "Commands", commands);
                add(&mut rows, "Chats", chats);
            }
            add(&mut rows, "Saved searches", saved);
            add(&mut rows, "People", people);
        }
        let messages = self.messages.read(cx);
        if !messages.found().is_empty() {
            rows.push(Row::Label(messages.heading()));
            rows.extend(messages.history_note().map(Row::Note));
            rows.extend((0..messages.found().len()).map(Row::Found));
        }
        rows
    }

    fn open_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        let event = match row {
            Row::Chat(id) => PaletteEvent::Open(id),
            Row::Person { jid, name } => PaletteEvent::StartChat(jid, name),
            Row::Command(command) => PaletteEvent::Run(command),
            Row::Found(at) => match self.messages.read(cx).found().get(at) {
                Some(found) => PaletteEvent::OpenMessage(found.chat.clone(), found.wire_id.clone()),
                None => return,
            },
            Row::Stored { text, .. } => {
                self.search.update(cx, |search, cx| {
                    search.set_text(&text, window, cx);
                    search.focus(window, cx);
                });
                self.remember(&text, cx);
                return;
            }
            Row::Label(_) | Row::Note(_) => return,
        };
        if matches!(event, PaletteEvent::OpenMessage(..)) {
            let text = self.typed.clone();
            self.remember(&text, cx);
        } else {
            self.search.update(cx, |search, cx| search.set_text("", window, cx));
        }
        cx.emit(event);
    }

    fn remember(&self, text: &str, cx: &mut Context<Self>) {
        let now = chrono::Local::now().timestamp();
        self.store.update(cx, |store, cx| {
            if store.settings().recent_searches {
                store.change_searches(|searches| searches::remember(searches, text, now), cx);
            }
        });
    }

    fn forget(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.change_searches(|searches| searches.retain(|search| search.text != text), cx);
        });
        self.rebuild(cx);
        self.search.update(cx, |search, cx| search.focus(window, cx));
        cx.notify();
    }

    fn on_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.typed.trim().is_empty() {
            return;
        }
        if let Some(Row::Stored { text, .. }) = self.rows.get(self.cursor).cloned() {
            cx.stop_propagation();
            self.forget(&text, window, cx);
        }
    }

    fn render_summary(&self) -> Option<AnyElement> {
        let line = |role: Role, label: SharedString| {
            div()
                .id("search-summary")
                .role(role)
                .aria_label(label)
                .flex_none()
                .px(px(22.))
                .pt(px(10.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .text_size(text_px(12.5))
        };
        if let Some(error) = &self.error {
            return Some(
                line(Role::Alert, error.message.clone().into())
                    .child(
                        div()
                            .truncate()
                            .text_color(themed_rgb(tertiary()))
                            .child(pointed_out(&self.typed, error)),
                    )
                    .child(div().text_color(themed_rgb(PRIMARY)).child(error.message.clone()))
                    .into_any_element(),
            );
        }
        (!self.query.is_plain()).then(|| {
            let description = SharedString::from(self.query.describe());
            line(Role::Status, description.clone())
                .text_color(themed_rgb(tertiary()))
                .child(div().truncate().child(description))
                .into_any_element()
        })
    }

    fn render_row(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        let count = self.rows.iter().filter(|row| row.opens()).count();
        let place = self.rows[..ix].iter().filter(|row| row.opens()).count() + 1;
        let selected = ix == self.cursor;
        let item = |label: String, height: f32| {
            div()
                .id(("palette-row", ix))
                .role(Role::ListBoxOption)
                .aria_label(label)
                .aria_selected(selected)
                .aria_position_in_set(place)
                .aria_size_of_set(count)
                .w_full()
                .h(px(height))
                .px(px(10.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .cursor_pointer()
                .when(selected, |el| el.bg(themed_rgb(FOCUS)))
                .when(!selected, |el| el.hover(|style| style.bg(themed_rgb(HOVER))))
                .on_click(cx.listener(move |this, _, window, cx| this.open_row(ix, window, cx)))
        };
        let glyph = |name: &str| {
            div()
                .w(px(26.))
                .flex_none()
                .flex()
                .justify_center()
                .child(icon(name, 17., if selected { PRIMARY } else { SECONDARY }))
        };
        let title = |text: SharedString| div().flex_1().min_w(px(0.)).truncate().font_weight(FontWeight::MEDIUM).child(text);
        let note = |text: SharedString| {
            div()
                .flex_none()
                .max_w(relative(0.45))
                .truncate()
                .text_size(text_px(12.))
                .text_color(themed_rgb(tertiary()))
                .child(text)
        };
        match row {
            Row::Label(label) => div()
                .id(("palette-label", ix))
                .role(Role::Status)
                .aria_label(label.clone())
                .px(px(10.))
                .pt(px(12.))
                .pb(px(5.))
                .text_size(text_px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(themed_rgb(tertiary()))
                .child(label.to_uppercase())
                .into_any_element(),
            Row::Note(text) => div()
                .id("history-note")
                .role(Role::Status)
                .aria_label(text.clone())
                .px(px(10.))
                .pb(px(8.))
                .text_size(text_px(12.5))
                .text_color(themed_rgb(tertiary()))
                .child(text)
                .into_any_element(),
            Row::Chat(id) => {
                let Some(chat) = self.store.read(cx).chat(&id).map(Chat::without_messages) else {
                    return div().into_any_element();
                };
                let kind = match (chat.archived, chat.group, chat.unread) {
                    (true, ..) => "Archived".to_string(),
                    (_, _, unread) if unread > 0 => format!("{unread} unread"),
                    (_, true, _) => "Group".to_string(),
                    _ => String::new(),
                };
                item(format!("Open chat {}", chat.name), ROW_HEIGHT)
                    .child(chat_picture(&chat, 26., window, cx))
                    .child(title(chat.name.clone()))
                    .child(note(kind.into()))
                    .into_any_element()
            }
            Row::Person { jid, name } => item(format!("Start a chat with {name}"), ROW_HEIGHT)
                .child(avatar(initials(&name), tint_for(&jid), 26.))
                .child(title(name.into()))
                .child(note(phone_label(&jid).into()))
                .into_any_element(),
            Row::Command(command) => {
                let label = command.label(&self.situation(cx));
                let keys = command
                    .shortcut()
                    .map(|name| keystroke_label(&self.store.read(cx).settings().shortcut(name)));
                item(label.to_string(), ROW_HEIGHT)
                    .child(glyph(command.icon()))
                    .child(title(label.into()))
                    .children(keys.filter(|keys| !keys.is_empty()).map(kbd))
                    .into_any_element()
            }
            Row::Stored { text, name } => {
                let saved = !name.is_empty();
                let shown = if saved { name } else { text.clone() };
                let forgotten = text.clone();
                item(format!("Search for {shown}"), ROW_HEIGHT)
                    .pr(px(4.))
                    .child(glyph(if saved { "bookmark" } else { "clock" }))
                    .child(title(shown.clone().into()))
                    .when(saved, |el| el.child(note(text.into())))
                    .child(
                        pressable(div().id(("palette-forget", ix)), Role::Button, format!("Remove the search {shown}"))
                            .size(px(28.))
                            .flex_none()
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.forget(&forgotten, window, cx);
                            }))
                            .child(icon("close", 14., tertiary())),
                    )
                    .into_any_element()
            }
            Row::Found(at) => {
                let Some(found) = self.messages.read(cx).found().get(at).cloned() else {
                    return div().into_any_element();
                };
                let Some(chat) = self.store.read(cx).chat(&found.chat).map(Chat::without_messages) else {
                    return div().into_any_element();
                };
                let time = found_time(found.sent_at);
                let label = format!("Open message from {} in {}, {time}", found.sender, chat.name);
                let snippet = found.snippet.text.clone();
                let preview = marked(&format!("{}: ", found.sender), &found.snippet);
                item(label, FOUND_HEIGHT)
                    .aria_description(snippet)
                    .child(chat_picture(&chat, 32., window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().flex().items_center().gap(px(8.)).child(title(chat.name.clone())).child(note(time)))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text_px(13.))
                                    .text_color(themed_rgb(tertiary()))
                                    .child(preview),
                            ),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_results(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.error.is_some() {
            return div().flex_1().into_any_element();
        }
        if self.rows.is_empty() {
            let nothing = "No command, chat or message matches your search.";
            let state = EmptyState::new("palette-nothing", "Nothing found")
                .description(match self.messages.read(cx).history_note() {
                    Some(note) => format!("{nothing} {note}"),
                    None => nothing.to_string(),
                })
                .illustration(Illustration::Search);
            return div()
                .flex_1()
                .min_h(px(0.))
                .px(px(12.))
                .pt(px(40.))
                .child(state.colors(empty_colors(SHEET)).animated(true))
                .into_any_element();
        }
        div()
            .id("palette-results")
            .role(Role::ListBox)
            .aria_label("Results")
            .flex_1()
            .min_h(px(0.))
            .px(px(8.))
            .pb(px(8.))
            .child(
                list(self.list.clone(), cx.processor(|this, ix, window, cx| this.render_row(ix, window, cx))).size_full(),
            )
            .into_any_element()
    }
}

fn add(rows: &mut Vec<Row>, label: &'static str, found: Vec<Row>) {
    if !found.is_empty() {
        rows.push(Row::Label(label.into()));
        rows.extend(found);
    }
}

fn pointed_out(text: &str, error: &SearchError) -> StyledText {
    let start = text.floor_char_boundary(error.at.start.min(text.len()));
    let end = text.ceil_char_boundary(error.at.end.clamp(start, text.len()));
    let before = text[..start].chars().rev().take(ERROR_AROUND).collect::<Vec<_>>();
    let cut = if text[..start].chars().count() > ERROR_AROUND { "…" } else { "" };
    let before = format!("{cut}{}", before.into_iter().rev().collect::<String>());
    let wrong = if start == end { " " } else { &text[start..end] };
    let wrong_style = HighlightStyle {
        color: Some(themed_rgb(STRONG).into()),
        background_color: Some(themed_rgb(NEST).into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: true,
        }),
        ..Default::default()
    };
    StyledText::new(format!("{before}{wrong}{}", &text[end..]))
        .with_highlights([(before.len()..before.len() + wrong.len(), wrong_style)])
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picking = self.search.read(cx).is_picking();
        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000b0))
            .flex()
            .items_center()
            .justify_center()
            .p(px(20.))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Closed)))
            .child(
                div()
                    .id("palette")
                    .role(Role::Dialog)
                    .aria_label("Search and commands")
                    .tab_group()
                    .w(px(600.))
                    .max_w_full()
                    .h(px(500.))
                    .max_h_full()
                    .overflow_hidden()
                    .rounded(px(14.))
                    .bg(themed_rgb(SHEET))
                    .border_1()
                    .border_color(themed_rgb(MENU_LINE))
                    .flex()
                    .flex_col()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .capture_action(cx.listener(|this, _: &Delete, window, cx| this.on_delete(window, cx)))
                    .child(
                        div()
                            .pt(px(12.))
                            .flex()
                            .flex_col()
                            .flex_none()
                            .when(picking, |el| el.flex_1().min_h(px(0.)))
                            .child(self.search.clone()),
                    )
                    .when(!picking, |el| el.children(self.render_summary()).child(self.render_results(cx)))
                    .focus_trap("palette-trap", &self.focus),
            )
    }
}

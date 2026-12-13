use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::formatting::plain;
use crate::images::{Fit, picture};
use crate::db::FoundMessage;
use crate::model::{Chat, ChatId, Filter, Timestamp, local_time, today};
use crate::palette::px;
use crate::palette::*;
use crate::search::{Query, SearchError, find_folded, parse};
use crate::settings::MAIN_KEY;
use crate::store::{Link, Store};
use gpui_empty_states::{EmptyState, EmptyStateAction, Illustration};

use crate::ui::parts::{avatar, empty_colors, icon, icon_button, kbd, pressable, tick};

const ROW_HEIGHT: f32 = 60.;
const LABEL_HEIGHT: f32 = 35.;
const WIDE_FROM: f32 = 330.;
const RAIL_GAP: f32 = 13.;
const RAIL_ROW: f32 = 56.;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
const MESSAGE_RESULTS: i64 = 50;
const MESSAGE_QUERY_MIN: usize = 2;
const SNIPPET_LEAD: usize = 24;
const SNIPPET_LENGTH: usize = 200;

pub enum SidebarEvent {
    Open(ChatId),
    OpenMessage(ChatId, String),
    KeepSearch,
    NewChat,
    NewStatus,
    Settings,
    Search,
}

#[derive(Clone, PartialEq)]
enum Row {
    Label(&'static str),
    Chat(ChatId),
    Found(usize),
}

struct Found {
    chat: ChatId,
    wire_id: String,
    sender: SharedString,
    sent_at: Timestamp,
    snippet: SharedString,
}

pub struct Sidebar {
    store: Entity<Store>,
    search: Entity<InputState>,
    focus: FocusHandle,
    filter: Filter,
    rows: Vec<Row>,
    found: Vec<Found>,
    query: Query,
    query_error: Option<SearchError>,
    chat_text: Option<String>,
    description: SharedString,
    search_generation: u64,
    cursor: Option<usize>,
    list: ListState,
    rail: bool,
    store_revision: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

impl Sidebar {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search chats and messages"));
        let subscriptions = vec![
            cx.observe(&store, |this, store, cx| {
                let revision = store.read(cx).list_revision();
                if this.store_revision != revision {
                    this.store_revision = revision;
                    this.rebuild(cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    this.cursor = None;
                    this.read_query(cx);
                    this.search_messages(cx);
                    this.rebuild(cx);
                    this.list.scroll_to(ListOffset::default());
                    cx.notify();
                }
                InputEvent::PressEnter { secondary, .. } => this.open_cursor_or_first(*secondary, cx),
                _ => {}
            }),
        ];
        let mut sidebar = Self {
            store,
            search,
            focus: cx.focus_handle(),
            filter: Filter::All,
            rows: Vec::new(),
            found: Vec::new(),
            query: Query::default(),
            query_error: None,
            chat_text: Some(String::new()),
            description: SharedString::default(),
            search_generation: 0,
            cursor: None,
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            rail: false,
            store_revision: 0,
            _subscriptions: subscriptions,
        };
        sidebar.rebuild(cx);
        sidebar
    }

    pub fn remeasure(&self) {
        self.list.remeasure();
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
    }

    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).focus_handle(cx).is_focused(window)
    }

    pub fn list_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn chat_at(&self, place: usize) -> Option<ChatId> {
        self.rows
            .iter()
            .filter_map(|row| match row {
                Row::Chat(id) => Some(id.clone()),
                _ => None,
            })
            .nth(place)
    }

    pub fn has_query(&self, cx: &App) -> bool {
        !self.search.read(cx).value().is_empty()
    }

    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.cursor = None;
        self.read_query(cx);
        self.search_messages(cx);
        self.rebuild(cx);
        cx.notify();
    }

    pub fn move_cursor(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let chats: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| matches!(row, Row::Chat(_) | Row::Found(_)).then_some(ix))
            .collect();
        if chats.is_empty() {
            return;
        }
        let current = self.store.read(cx).current_id().cloned();
        let start = self
            .cursor
            .or_else(|| {
                let current = current?;
                self.rows.iter().position(|row| *row == Row::Chat(current.clone()))
            })
            .and_then(|ix| chats.iter().position(|&c| c == ix));
        let next = match start {
            Some(at) => (at as isize + step).clamp(0, chats.len() as isize - 1) as usize,
            None => 0,
        };
        self.cursor = Some(chats[next]);
        self.list.scroll_to_reveal_item(chats[next]);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cursor.is_some() {
            window.focus(&self.focus, cx);
        } else {
            self.search.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub fn open_cursor_or_first(&mut self, keep: bool, cx: &mut Context<Self>) {
        let target = self
            .cursor
            .and_then(|ix| self.rows.get(ix).cloned())
            .or_else(|| {
                self.rows
                    .iter()
                    .find(|row| matches!(row, Row::Chat(_) | Row::Found(_)))
                    .cloned()
            });
        match target {
            Some(Row::Chat(id)) => {
                if !keep {
                    self.cursor = None;
                }
                cx.emit(SidebarEvent::Open(id));
            }
            Some(Row::Found(ix)) => self.open_found(ix, keep, cx),
            _ => return,
        }
        if keep {
            cx.emit(SidebarEvent::KeepSearch);
        }
    }

    fn open_found(&mut self, ix: usize, keep: bool, cx: &mut Context<Self>) {
        let Some(found) = self.found.get(ix) else {
            return;
        };
        let event = SidebarEvent::OpenMessage(found.chat.clone(), found.wire_id.clone());
        if !keep {
            self.cursor = None;
        }
        cx.emit(event);
    }

    fn read_query(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().to_string();
        match parse(&text) {
            Ok(query) => {
                let plain = query.is_plain();
                self.chat_text = plain.then_some(text);
                self.description = if plain {
                    SharedString::default()
                } else {
                    query.describe().into()
                };
                self.query = query;
                self.query_error = None;
            }
            Err(error) => self.query_error = Some(error),
        }
    }

    fn search_line(&self, cx: &App) -> Option<(SharedString, bool)> {
        if let Some(error) = &self.query_error {
            return Some((error.message.clone().into(), true));
        }
        (!self.description.is_empty() && !self.search.read(cx).value().is_empty())
            .then(|| (self.description.clone(), false))
    }

    fn search_messages(&mut self, cx: &mut Context<Self>) {
        if self.query_error.is_some() {
            return;
        }
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        let query = self.query.clone();
        let typed = self.search.read(cx).value().trim().chars().count();
        if query.node.is_none() || (query.is_plain() && typed < MESSAGE_QUERY_MIN) {
            self.found.clear();
            return;
        }
        let today = today();
        let path = self.store.read(cx).database_path().to_path_buf();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let current = this
                .update(cx, |this, _| this.search_generation == generation)
                .unwrap_or(false);
            if !current {
                return;
            }
            let search_query = query.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::db::read(&path, |db| {
                        crate::db::search_all_messages(db, &search_query, today, MESSAGE_RESULTS)
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                if this.search_generation != generation {
                    return;
                }
                match result {
                    Ok(found) => {
                        let store = this.store.read(cx);
                        this.found = found
                            .into_iter()
                            .filter(|found| store.chat(&found.chat).is_some())
                            .map(|found| Found::new(found, query.first_term()))
                            .collect();
                    }
                    Err(error) => eprintln!("could not search all chats: {error}"),
                }
                this.rebuild(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let collapsed = store.settings().sidebar_collapsed;
        let chats = match &self.chat_text {
            _ if collapsed => store.visible_chats(Filter::All, ""),
            Some(text) => store.visible_chats(self.filter, text),
            None => Vec::new(),
        };
        let mut rows = Vec::with_capacity(chats.len() + 2);
        let mut section = None;
        for chat in chats {
            if section != Some(chat.pinned) {
                section = Some(chat.pinned);
                rows.push(Row::Label(if chat.pinned { "Pinned" } else { "Recent" }));
            }
            rows.push(Row::Chat(chat.id.clone()));
        }
        if !collapsed && !self.found.is_empty() {
            rows.push(Row::Label("Messages"));
            rows.extend((0..self.found.len()).map(Row::Found));
        }
        if rows != self.rows {
            let top = self.list.logical_scroll_top();
            self.rows = rows;
            self.list.reset(self.rows.len());
            self.list.scroll_to(top);
        }
        if self.rail != collapsed {
            self.rail = collapsed;
            self.list.remeasure();
        }
        if self.cursor.is_some_and(|ix| ix >= self.rows.len()) {
            self.cursor = None;
        }
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.cursor = None;
        self.rebuild(cx);
        self.list.scroll_to(ListOffset::default());
        cx.notify();
    }

    fn render_row(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.rows.get(ix).cloned() {
            Some(Row::Label(_)) if self.rail => div()
                .w_full()
                .h(px(RAIL_GAP))
                .when(ix > 0, |el| {
                    el.flex()
                        .items_center()
                        .justify_center()
                        .child(div().w(px(24.)).h(px(1.)).bg(themed_rgb(MENU_LINE)))
                })
                .into_any_element(),
            Some(Row::Label(label)) => div()
                .h(px(LABEL_HEIGHT))
                .px(px(10.))
                .pt(px(12.))
                .text_size(text_px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(themed_rgb(tertiary()))
                .child(label.to_uppercase())
                .into_any_element(),
            Some(Row::Chat(id)) => {
                let store = self.store.read(cx);
                let current = store.current_id() == Some(&id);
                let draft = (!current)
                    .then(|| store.draft(&id).cloned())
                    .flatten();
                let Some(chat) = store.chat(&id).map(Chat::without_messages) else {
                    return div().into_any_element();
                };
                if self.rail {
                    return rail_row(&chat, current, self.cursor == Some(ix), window, cx).into_any_element();
                }
                chat_row(&chat, current, self.cursor == Some(ix), draft, window, cx).into_any_element()
            }
            Some(Row::Found(at)) => {
                let Some(found) = self.found.get(at) else {
                    return div().into_any_element();
                };
                let Some(chat) = self.store.read(cx).chat(&found.chat).map(Chat::without_messages) else {
                    return div().into_any_element();
                };
                found_row(at, found, &chat, self.cursor == Some(ix), window, cx).into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn chip(&self, filter: Filter, label: &'static str, count: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.filter == filter;
        let (bg, fg, count_fg) = if on {
            (ACCENT, ON_ACCENT, CHIP_COUNT_ON_ACCENT)
        } else {
            (CANVAS, SECONDARY, tertiary())
        };
        let name = match count {
            Some(count) => format!("{label}, {count}"),
            None => label.to_string(),
        };
        pressable(div().id(label), Role::Button, name)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .h(px(28.))
            .px(px(11.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(themed_rgb(bg))
            .text_color(themed_rgb(fg))
            .text_size(text_px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(move |style| {
                if on {
                    style.bg(themed_rgb(ACCENT_ACTIVE))
                } else {
                    style.bg(themed_rgb(FIELD)).text_color(themed_rgb(STRONG))
                }
            })
            .when(on, |el| el.focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE))))
            .on_click(cx.listener(move |this, _, _, cx| this.set_filter(filter, cx)))
            .child(label)
            .children(count.map(|n| div().text_color(themed_rgb(count_fg)).child(n.to_string())))
    }
}

impl Sidebar {
    fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .pb(px(12.))
            .child(
                icon_button("rail-search", "search", 18., false)
                    .aria_label("Search chats")
                    .tooltip(|window, cx| Tooltip::new("Search chats").build(window, cx))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Search))),
            )
            .child(
                icon_button("new-chat", "compose", 18., false)
                    .tooltip(|window, cx| Tooltip::new("New chat").build(window, cx))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::NewChat))),
            )
            .child(
                div()
                    .id("chat-list")
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .px(px(8.))
                    .child(
                        list(self.list.clone(), cx.processor(|this, ix, window, cx| this.render_row(ix, window, cx)))
                            .size_full(),
                    ),
            )
            .child(
                icon_button("new-status", "status", 18., false)
                    .tooltip(|window, cx| Tooltip::new("New status").build(window, cx))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::NewStatus))),
            )
            .child(
                icon_button("open-settings", "settings", 17., false)
                    .tooltip(|window, cx| Tooltip::new("Settings and themes").build(window, cx))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Settings))),
            )
            .into_any_element()
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.rail {
            return self.render_rail(cx);
        }
        let store = self.store.read(cx);
        let unread = store.unread_chats();
        let groups = store.group_chats();
        let archived = store.archived_count();
        let summary = match (store.link(), store.syncing()) {
            (Link::Connecting, _) => "Connecting…".to_string(),
            (Link::Online, Some(Some(progress))) => format!("Syncing history · {progress}%"),
            (Link::Online, Some(None)) => "Syncing history…".to_string(),
            (Link::Online, None) if unread > 0 => format!("{unread} unread conversations"),
            (Link::Online, None) => "You are all caught up".to_string(),
        };
        let me = if store.me().is_empty() {
            SharedString::from("Me")
        } else {
            crate::model::initials(store.me())
        };
        let has_chats = store.has_visible_chats();
        let has_query = !self.search.read(cx).value().is_empty();
        let search_line = self.search_line(cx);
        let window_width = f32::from(window.viewport_size().width) / zoom();
        let wide = store.settings().sidebar_in(window_width) >= WIDE_FROM;
        let empty = self.rows.is_empty();

        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h(px(0.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(20.))
                    .pt(px(4.))
                    .pb(px(14.))
                    .child(
                        div()
                            .child(
                                div()
                                    .text_size(text_px(if wide { 26. } else { 23. }))
                                    .line_height(text_px(30.))
                                    .font_weight(FontWeight(650.))
                                    .child("Messages"),
                            )
                            .child(div().text_size(text_px(12.)).text_color(themed_rgb(tertiary())).child(summary)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(if wide { 6. } else { 2. }))
                            .child(
                                icon_button("new-status", "status", 18., false)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::NewStatus))),
                            )
                            .child(
                                icon_button("new-chat", "compose", 18., false)
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::NewChat))),
                            )
                            .child(
                                icon_button("open-settings", "settings", 17., false)
                                    .tooltip(|window, cx| Tooltip::new("Settings and themes").build(window, cx))
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SidebarEvent::Settings))),
                            )
                            .when(wide, |el| el.child(
                        div()
                            .size(px(36.))
                            .rounded_full()
                            .bg(themed_rgb(ACCENT))
                            .text_color(themed_rgb(ON_ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(text_px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(me),
                            )),
                    ),
            )
            .child(
                div()
                    .mx(px(12.))
                    .h(px(36.))
                    .pl(px(10.))
                    .pr(px(8.))
                    .rounded(px(8.))
                    .bg(themed_rgb(FIELD))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("search", 16., tertiary()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&self.search).appearance(false).text_size(text_px(13.5))),
                    )
                    .child(kbd(format!("{MAIN_KEY} K"))),
            )
            .child(match search_line {
                Some((text, error)) => div()
                    .id("search-summary")
                    .role(if error { Role::Alert } else { Role::Status })
                    .aria_label(text.clone())
                    .mx(px(12.))
                    .mt(px(10.))
                    .mb(px(6.))
                    .min_h(px(28.))
                    .flex()
                    .items_center()
                    .text_size(text_px(12.5))
                    .text_color(themed_rgb(if error { PRIMARY } else { tertiary() }))
                    .child(div().min_w(px(0.)).truncate().child(text))
                    .into_any_element(),
                None => div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .px(px(12.))
                    .pt(px(10.))
                    .pb(px(6.))
                    .child(self.chip(Filter::All, "All", None, cx))
                    .child(self.chip(Filter::Unread, "Unread", Some(unread), cx))
                    .child(self.chip(Filter::Groups, "Groups", Some(groups), cx))
                    .when(archived > 0 || self.filter == Filter::Archived, |el| {
                        el.child(self.chip(Filter::Archived, "Archived", Some(archived), cx))
                    })
                    .into_any_element(),
            })
            .child(if empty {
                let state = if has_query {
                    EmptyState::new("sidebar-no-results", "Nothing found")
                        .description("No chat or message matches your search.")
                        .illustration(Illustration::Search)
                        .action(
                            EmptyStateAction::new("sidebar-clear", "Clear search")
                                .secondary()
                                .on_click(cx.listener(|this, _, window, cx| this.clear_search(window, cx))),
                        )
                } else if !has_chats {
                    EmptyState::new("sidebar-no-chats", "No chats yet")
                        .description("Your chats appear here while WhatsApp syncs.")
                        .illustration(Illustration::Inbox)
                } else {
                    match self.filter {
                        Filter::Unread => EmptyState::new("sidebar-caught-up", "All caught up")
                            .description("There are no unread chats.")
                            .illustration(Illustration::Activity),
                        Filter::Archived => EmptyState::new("sidebar-no-archive", "Nothing archived")
                            .description("Chats you archive are kept here.")
                            .illustration(Illustration::Records),
                        _ => EmptyState::new("sidebar-no-groups", "No groups")
                            .description("Group chats you are in appear here.")
                            .illustration(Illustration::Projects),
                    }
                };
                div()
                    .flex_1()
                    .px(px(12.))
                    .pt(px(24.))
                    .child(state.colors(empty_colors(CANVAS)).animated(true))
                    .into_any_element()
            } else {
                div()
                    .id("chat-list")
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h(px(0.))
                    .pl(px(12.))
                    .pr(px(8.))
                    .pb(px(12.))
                    .child(
                        list(self.list.clone(), cx.processor(|this, ix, window, cx| this.render_row(ix, window, cx)))
                            .size_full(),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }
}

fn chat_row(
    chat: &Chat,
    current: bool,
    cursor: bool,
    draft: Option<SharedString>,
    window: &Window,
    cx: &mut Context<Sidebar>,
) -> impl IntoElement {
    let id = chat.id.clone();
    let hovered = chat.id.clone();
    let unread = chat.unread > 0;
    let bg = if cursor {
        Some(FOCUS)
    } else if current {
        Some(ACTIVE)
    } else {
        None
    };
    let time = chat.last_at().map(list_time).unwrap_or_default();

    let row = div()
        .id(SharedString::from(format!("row-{id}")))
        .role(Role::Button)
        .aria_label(format!("Open chat with {}", chat.name))
        .aria_description(if unread { format!("{} unread messages", chat.unread) } else { chat.status.to_string() })
        .focusable()
        .tab_index(0)
        .focus_visible(|style| style.bg(themed_rgb(FOCUS)))
        .h(px(ROW_HEIGHT))
        .w_full()
        .px(px(10.))
        .rounded(px(9.))
        .flex()
        .items_center()
        .gap(px(12.))
        .cursor_pointer()
        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
            if *over {
                this.store.update(cx, |store, cx| store.prefetch(&hovered, cx));
            }
        }))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(SidebarEvent::Open(id.clone()))));
    let row = match bg {
        Some(color) => row.bg(themed_rgb(color)),
        None => row.hover(|style| style.bg(themed_rgb(HOVER))),
    };

    let picture = chat_picture(chat, 38., window, cx);
    row.child(picture).child(
        div()
            .flex_1()
            .min_w(px(0.))
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(text_px(14.))
                            .font_weight(if unread { FontWeight(650.) } else { FontWeight::MEDIUM })
                            .text_color(themed_rgb(if unread { STRONG } else { PRIMARY }))
                            .child(chat.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(text_px(11.5))
                            .text_color(themed_rgb(if unread { PRIMARY } else { tertiary() }))
                            .when(unread, |el| el.font_weight(FontWeight::SEMIBOLD))
                            .child(time),
                    ),
            )
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(preview(chat, draft, unread))
                    .when(chat.muted, |el| el.child(icon("mute", 13., tertiary())))
                    .when(chat.pinned, |el| el.child(icon("pin", 13., tertiary())))
                    .when(unread, |el| {
                        let (bg, fg) = if chat.muted {
                            (QUIET_BADGE, SECONDARY)
                        } else {
                            (ACCENT, ON_ACCENT)
                        };
                        el.child(
                            div()
                                .flex_none()
                                .min_w(px(19.))
                                .h(px(19.))
                                .px(px(6.))
                                .rounded(px(10.))
                                .bg(themed_rgb(bg))
                                .text_color(themed_rgb(fg))
                                .text_size(text_px(11.))
                                .font_weight(FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(chat.unread.to_string()),
                        )
                    }),
            ),
    )
}

/**
 * @name chat_picture
 * @description The round picture of a chat, or its initials when there is none or it is still loading.
 *
 * @example
 * chat_picture(&chat, 38., window, cx)
 */
pub fn chat_picture(chat: &Chat, size: f32, window: &Window, cx: &mut App) -> AnyElement {
    chat.avatar
        .as_ref()
        .and_then(|path| picture(path, Fit::Avatar, window, cx))
        .map(|image| {
            img(image)
                .size(px(size))
                .flex_none()
                .rounded_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        })
        .unwrap_or_else(|| avatar(chat.initials.clone(), chat.tint, size).into_any_element())
}

fn rail_row(chat: &Chat, current: bool, cursor: bool, window: &Window, cx: &mut Context<Sidebar>) -> impl IntoElement {
    let id = chat.id.clone();
    let name = chat.name.clone();
    let unread = chat.unread > 0;
    let fill = if cursor {
        Some(FOCUS)
    } else if current {
        Some(ACTIVE)
    } else {
        None
    };
    pressable(
        div().id(SharedString::from(format!("rail-{id}"))),
        Role::Button,
        format!("Open chat with {name}"),
    )
    .aria_description(if unread { format!("{} unread messages", chat.unread) } else { String::new() })
    .relative()
    .h(px(RAIL_ROW))
    .w_full()
    .rounded(px(9.))
    .flex()
    .items_center()
    .justify_center()
    .cursor_pointer()
    .when_some(fill, |el, fill| el.bg(themed_rgb(fill)))
    .when(fill.is_none(), |el| el.hover(|style| style.bg(themed_rgb(HOVER))))
    .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SidebarEvent::Open(id.clone()))))
    .child(chat_picture(chat, 42., window, cx))
    .when(unread, |el| {
        let (bg, fg) = if chat.muted { (QUIET_BADGE, SECONDARY) } else { (ACCENT, ON_ACCENT) };
        el.child(
            div()
                .absolute()
                .top(px(5.))
                .right(px(4.))
                .min_w(px(18.))
                .h(px(18.))
                .px(px(5.))
                .rounded(px(9.))
                .bg(themed_rgb(bg))
                .text_color(themed_rgb(fg))
                .text_size(text_px(10.5))
                .font_weight(FontWeight::BOLD)
                .flex()
                .items_center()
                .justify_center()
                .child(chat.unread.to_string()),
        )
    })
}

impl Found {
    fn new(found: FoundMessage, term: Option<&str>) -> Self {
        Self {
            chat: found.chat.into(),
            wire_id: found.wire_id,
            sender: found.sender.label(),
            sent_at: local_time(found.ts),
            snippet: snippet(&found.text, term),
        }
    }
}

fn snippet(text: &str, term: Option<&str>) -> SharedString {
    let flat = text.replace(['\n', '\r'], " ");
    let before = term.and_then(|term| find_folded(&flat, term)).unwrap_or(0);
    let skip = before.saturating_sub(SNIPPET_LEAD);
    let shown: String = flat.chars().skip(skip).take(SNIPPET_LENGTH).collect();
    if skip > 0 {
        format!("…{shown}").into()
    } else {
        shown.into()
    }
}

fn found_row(
    at: usize,
    found: &Found,
    chat: &Chat,
    cursor: bool,
    window: &Window,
    cx: &mut Context<Sidebar>,
) -> impl IntoElement {
    let time = found_time(found.sent_at);
    pressable(
        div().id(SharedString::from(format!("found-{at}"))),
        Role::Button,
        format!("Open message from {} in {}, {time}", found.sender, chat.name),
    )
    .aria_description(found.snippet.clone())
    .h(px(ROW_HEIGHT))
    .w_full()
    .px(px(10.))
    .rounded(px(9.))
    .flex()
    .items_center()
    .gap(px(12.))
    .cursor_pointer()
    .when(cursor, |el| el.bg(themed_rgb(FOCUS)))
    .when(!cursor, |el| el.hover(|style| style.bg(themed_rgb(HOVER))))
    .on_click(cx.listener(move |this, _, _, cx| this.open_found(at, false, cx)))
    .child(chat_picture(chat, 38., window, cx))
    .child(
        div()
            .flex_1()
            .min_w(px(0.))
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(text_px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(themed_rgb(PRIMARY))
                            .child(chat.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(text_px(11.5))
                            .text_color(themed_rgb(tertiary()))
                            .child(time),
                    ),
            )
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .text_size(text_px(13.))
                    .text_color(themed_rgb(tertiary()))
                    .child(div().truncate().child(format!("{}: {}", found.sender, found.snippet))),
            ),
    )
}

fn found_time(at: Timestamp) -> SharedString {
    if at.year() == today().year() {
        list_time(at)
    } else {
        format!("{} {}", day_month(at.date()), at.year()).into()
    }
}

fn preview(chat: &Chat, draft: Option<SharedString>, unread: bool) -> Div {
    let base = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_center()
        .gap(px(4.))
        .overflow_hidden()
        .text_size(text_px(13.))
        .text_color(themed_rgb(if unread { SECONDARY } else { tertiary() }));
    if chat.typing {
        return base.child(
            div()
                .text_color(themed_rgb(PRIMARY))
                .font_weight(FontWeight::MEDIUM)
                .child("typing…"),
        );
    }
    if let Some(draft) = draft {
        return base.child(div().truncate().child(format!("Draft: {draft}")));
    }
    let Some(message) = chat.last() else {
        return base;
    };
    if message.revoked {
        return base.child(div().truncate().child("This message was deleted"));
    }
    let media_icon = message.media.icon();
    let body: SharedString = if message.text.is_empty() {
        message.media.summary().unwrap_or_default()
    } else {
        plain(&message.text).replace('\n', " ").into()
    };
    let prefix = if message.sender.is_me() {
        "You: ".to_string()
    } else if chat.group {
        format!("{}: ", message.sender.label())
    } else {
        String::new()
    };
    base.when(message.sender.is_me(), |el| el.child(tick(message.delivery)))
        .when_some(media_icon, |el, name| el.child(icon(name, 13., tertiary())))
        .child(div().truncate().child(format!("{prefix}{body}")))
}

fn list_time(at: Timestamp) -> SharedString {
    let date = at.date();
    let diff = (today() - date).num_days();
    match diff {
        0 => at.format("%H:%M").to_string().into(),
        1 => "Yesterday".into(),
        2..=6 => date.format("%a").to_string().into(),
        _ => day_month(date).into(),
    }
}

fn day_month(date: NaiveDate) -> String {
    format!("{} {}", date.day(), date.format("%b"))
}

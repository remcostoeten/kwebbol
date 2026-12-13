use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::formatting::plain;
use crate::images::{Fit, picture};
use crate::db::{Cancel, FoundMessage};
use crate::model::{Chat, ChatId, Filter, Timestamp, initials, local_time, phone_label, tint_for, today};
use crate::palette::px;
use crate::palette::*;
use crate::search::{Excerpt, Query, SearchError, excerpt, parse};
use crate::searches;
use crate::store::{Link, Store};
use gpui_empty_states::{EmptyState, EmptyStateAction, Illustration};

use crate::ui::parts::{avatar, empty_colors, icon, icon_button, pressable, tick};
use crate::ui::search_field::{SearchField, SearchFieldEvent};

const ROW_HEIGHT: f32 = 60.;
const LABEL_HEIGHT: f32 = 35.;
const WIDE_FROM: f32 = 330.;
const RAIL_GAP: f32 = 13.;
const RAIL_ROW: f32 = 56.;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
const MESSAGE_RESULTS: usize = 50;
const LOAD_MORE_WITHIN: usize = 15;
const MESSAGE_QUERY_MIN: usize = 2;
const PEOPLE_RESULTS: usize = 8;
const RECENT_SHOWN: usize = 5;
const ERROR_AROUND: usize = 16;

pub enum SidebarEvent {
    Open(ChatId),
    OpenMessage(ChatId, String),
    StartChat(String, String),
    KeepSearch,
    NewChat,
    NewStatus,
    Settings,
    Search,
}

#[derive(Clone, PartialEq)]
enum Row {
    Label(SharedString),
    Chat(ChatId),
    Person { jid: String, name: String },
    Stored { text: String, name: String },
    Note(SharedString),
    Found(usize),
}

impl Row {
    fn opens(&self) -> bool {
        !matches!(self, Row::Label(_) | Row::Note(_))
    }
}

struct Found {
    chat: ChatId,
    wire_id: String,
    sender: SharedString,
    sent_at: Timestamp,
    snippet: Excerpt,
}

pub struct Sidebar {
    store: Entity<Store>,
    search: Entity<SearchField>,
    searching: bool,
    within: FocusHandle,
    focus: FocusHandle,
    filter: Filter,
    rows: Vec<Row>,
    found: Vec<Found>,
    last_found: Option<FoundMessage>,
    more: bool,
    total: Option<usize>,
    oldest: Option<NaiveDate>,
    running: Cancel,
    query: Query,
    query_error: Option<SearchError>,
    chat_text: Option<String>,
    query_text: String,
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
        let search = cx.new(|cx| SearchField::new(store.clone(), window, cx));
        let within = cx.focus_handle();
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
            cx.subscribe_in(&search, window, |this, search, event: &SearchFieldEvent, window, cx| match event {
                SearchFieldEvent::Changed => {
                    this.cursor = None;
                    this.read_query(cx);
                    this.search_messages(cx);
                    this.rebuild(cx);
                    this.list.scroll_to(ListOffset::default());
                    cx.notify();
                }
                SearchFieldEvent::Focused => {
                    this.searching = true;
                    this.rebuild(cx);
                    cx.notify();
                }
                SearchFieldEvent::Enter { keep } => match &this.query_error {
                    Some(error) => {
                        let wrong = error.at.clone();
                        search.update(cx, |search, cx| search.select(wrong, cx));
                    }
                    None => this.open_cursor_or_first(*keep, window, cx),
                },
            }),
            cx.on_focus_out(&within, window, |this, _, _, cx| {
                this.searching = false;
                if !this.has_query(cx) {
                    this.cursor = None;
                }
                this.rebuild(cx);
                cx.notify();
            }),
        ];
        let mut sidebar = Self {
            store,
            search,
            searching: false,
            within,
            focus: cx.focus_handle(),
            filter: Filter::All,
            rows: Vec::new(),
            found: Vec::new(),
            last_found: None,
            more: false,
            total: None,
            oldest: None,
            running: Cancel::default(),
            query: Query::default(),
            query_error: None,
            chat_text: Some(String::new()),
            query_text: String::new(),
            description: SharedString::default(),
            search_generation: 0,
            cursor: None,
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            rail: false,
            store_revision: 0,
            _subscriptions: subscriptions,
        };
        let weak = cx.entity().downgrade();
        sidebar.list.set_scroll_handler(move |event, _, cx| {
            let end = event.visible_range.end;
            weak.update(cx, |this, cx| this.load_more_near(end, cx)).ok();
        });
        sidebar.rebuild(cx);
        sidebar
    }

    pub fn remeasure(&self) {
        self.list.remeasure();
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.focus_all(window, cx));
    }

    pub fn save_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query_error.is_none() {
            self.search.update(cx, |search, cx| search.start_naming(window, cx));
        }
    }

    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).is_focused(window, cx)
    }

    /**
     * @name focus_list
     * @description Moves the focus to the chat list, with the open chat selected, and says whether there is a list to move to.
     *
     * @example
     * sidebar.focus_list(window, cx);
     */
    pub fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let current = self.store.read(cx).current_id().cloned();
        let place = current
            .and_then(|current| self.rows.iter().position(|row| *row == Row::Chat(current.clone())))
            .or_else(|| self.rows.iter().position(Row::opens));
        let Some(place) = place else {
            return false;
        };
        self.cursor = Some(place);
        self.list.scroll_to_reveal_item(place);
        window.focus(&self.focus, cx);
        cx.notify();
        true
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
        !self.search.read(cx).text(cx).is_empty()
    }

    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_search("", window, cx);
    }

    fn run_search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.set_text(text, window, cx));
    }

    pub fn move_cursor(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let chats: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| row.opens().then_some(ix))
            .collect();
        if chats.is_empty() {
            return;
        }
        let from_top = self.has_query(cx) || self.rows.iter().any(|row| matches!(row, Row::Stored { .. }));
        let current = self.store.read(cx).current_id().cloned().filter(|_| !from_top);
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
        self.load_more_near(chats[next], cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cursor.is_some() {
            window.focus(&self.focus, cx);
        } else {
            self.search.update(cx, |search, cx| search.focus(window, cx));
        }
    }

    pub fn open_cursor_or_first(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.search.read(cx).text(cx);
        let target = self.cursor.and_then(|ix| self.rows.get(ix)).or_else(|| {
            let named = |row: &&Row| matches!(row, Row::Stored { name, .. } if !name.is_empty() && name == typed.trim());
            self.rows.iter().find(named).or_else(|| {
                self.rows
                    .iter()
                    .find(|row| matches!(row, Row::Chat(_) | Row::Person { .. } | Row::Found(_)))
                    .or_else(|| self.rows.iter().find(|row| row.opens()))
            })
        });
        let Some(target) = target.cloned() else {
            return;
        };
        let runs_search = matches!(target, Row::Stored { .. });
        if !keep {
            self.cursor = None;
        }
        self.open_row(target, window, cx);
        if keep && !runs_search {
            cx.emit(SidebarEvent::KeepSearch);
        }
    }

    fn open_row(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let opened_message = matches!(row, Row::Found(_));
        let event = match row {
            Row::Chat(id) => SidebarEvent::Open(id),
            Row::Person { jid, name } => SidebarEvent::StartChat(jid, name),
            Row::Found(ix) => match self.found.get(ix) {
                Some(found) => SidebarEvent::OpenMessage(found.chat.clone(), found.wire_id.clone()),
                None => return,
            },
            Row::Stored { text, .. } => {
                self.run_search(&text, window, cx);
                self.search.update(cx, |search, cx| search.focus(window, cx));
                self.remember(&text, cx);
                return;
            }
            Row::Label(_) | Row::Note(_) => return,
        };
        if opened_message || !self.query.is_plain() {
            let text = self.search.read(cx).text(cx);
            self.remember(&text, cx);
        }
        cx.emit(event);
    }

    fn remember(&self, text: &str, cx: &mut Context<Self>) {
        if self.query_error.is_some() {
            return;
        }
        let now = chrono::Local::now().timestamp();
        self.store.update(cx, |store, cx| {
            if store.settings().recent_searches {
                store.change_searches(|searches| searches::remember(searches, text, now), cx);
            }
        });
    }

    /**
     * @name forget_cursor
     * @description Removes the recent or saved search under the cursor, and says whether there was one.
     *
     * @example
     * sidebar.forget_cursor(cx);
     */
    pub fn forget_cursor(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Row::Stored { text, .. }) = self.cursor.and_then(|ix| self.rows.get(ix)).cloned() else {
            return false;
        };
        self.forget(&text, cx);
        true
    }

    fn forget(&mut self, text: &str, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            store.change_searches(|searches| searches.retain(|search| search.text != text), cx);
        });
    }

    fn read_query(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).text(cx);
        self.query_text = text.clone();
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

    fn search_messages(&mut self, cx: &mut Context<Self>) {
        if self.query_error.is_some() {
            return;
        }
        self.running.cancel();
        self.running = Cancel::default();
        self.search_generation = self.search_generation.wrapping_add(1);
        self.more = false;
        self.total = None;
        let typed = self.search.read(cx).text(cx).trim().chars().count();
        if self.query.node.is_none() || (self.query.is_plain() && typed < MESSAGE_QUERY_MIN) {
            self.found.clear();
            self.last_found = None;
            return;
        }
        self.load_page(None, cx);
    }

    fn load_more_near(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.more && row + LOAD_MORE_WITHIN >= self.rows.len() {
            self.more = false;
            let last = self.last_found.take();
            self.load_page(last, cx);
        }
    }

    fn load_page(&mut self, after: Option<FoundMessage>, cx: &mut Context<Self>) {
        let generation = self.search_generation;
        let query = self.query.clone();
        let running = self.running.clone();
        let today = today();
        let path = self.store.read(cx).database_path().to_path_buf();
        cx.spawn(async move |this, cx| {
            let first = after.is_none();
            if first {
                cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            }
            let current = this
                .update(cx, |this, _| this.search_generation == generation)
                .unwrap_or(false);
            if !current {
                return;
            }
            let result = {
                let (path, query, running) = (path.clone(), query.clone(), running.clone());
                cx.background_executor()
                    .spawn(async move {
                        crate::db::read_until_cancelled(&path, &running, |db| {
                            crate::db::search_all_messages(db, &query, today, after.as_ref(), MESSAGE_RESULTS)
                        })
                    })
                    .await
            };
            let full = this
                .update(cx, |this, cx| this.show_page(result, generation, first, cx))
                .unwrap_or(false);
            if !first {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::db::read_until_cancelled(&path, &running, |db| {
                        let oldest = crate::db::oldest_day(db)?;
                        let total = if full { Some(crate::db::count_messages(db, &query, today)?) } else { None };
                        Ok((oldest, total))
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                if this.search_generation != generation {
                    return;
                }
                match result {
                    Ok(Some((oldest, total))) => {
                        this.oldest = oldest;
                        this.total = total.or(Some(this.found.len()));
                        this.rebuild(cx);
                        cx.notify();
                    }
                    Ok(None) => {}
                    Err(error) => eprintln!("could not count the search results: {error}"),
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_page(
        &mut self,
        result: Result<Option<Vec<FoundMessage>>, String>,
        generation: u64,
        first: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.search_generation != generation {
            return false;
        }
        let mut page = match result {
            Ok(Some(page)) => page,
            Ok(None) => return false,
            Err(error) => {
                eprintln!("could not search all chats: {error}");
                return false;
            }
        };
        let terms = self.query.terms();
        let shown: Vec<Found> = page.iter().map(|found| Found::new(found, &terms)).collect();
        if first {
            self.found.clear();
        }
        self.found.extend(shown);
        self.more = page.len() == MESSAGE_RESULTS;
        self.last_found = page.pop();
        self.rebuild(cx);
        cx.notify();
        self.more
    }

    fn history_note(&self) -> Option<SharedString> {
        let oldest = self.oldest?;
        self.query
            .reaches_before(oldest, today())
            .then(|| format!("Messages on this computer go back to {} {}.", day_month(oldest), oldest.year()).into())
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
        let typed = self.chat_text.as_deref().map(str::trim).filter(|_| !collapsed);
        if let Some(typed) = typed.filter(|typed| self.searching || !typed.is_empty()) {
            let stored = |search: &crate::db::StoredSearch, name: &str| Row::Stored {
                text: search.text.clone(),
                name: name.to_string(),
            };
            let recent = searches::recent(store.searches(), RECENT_SHOWN);
            if typed.is_empty() && !recent.is_empty() && store.settings().recent_searches {
                rows.push(Row::Label("Recent searches".into()));
                rows.extend(recent.into_iter().map(|search| stored(search, "")));
            }
            let saved = searches::saved(store.searches(), typed);
            if !saved.is_empty() {
                rows.push(Row::Label("Saved searches".into()));
                rows.extend(saved.into_iter().map(|search| stored(search, &search.name)));
            }
        }
        let mut section = None;
        for chat in chats {
            if section != Some(chat.pinned) {
                section = Some(chat.pinned);
                rows.push(Row::Label(if chat.pinned { "Pinned" } else { "Recent" }.into()));
            }
            rows.push(Row::Chat(chat.id.clone()));
        }
        if let Some(typed) = typed.filter(|typed| !typed.is_empty()) {
            let people: Vec<Row> = store
                .contacts(typed)
                .into_iter()
                .filter(|(jid, _)| store.chat(jid).is_none())
                .take(PEOPLE_RESULTS)
                .map(|(jid, name)| Row::Person { jid, name })
                .collect();
            if !people.is_empty() {
                rows.push(Row::Label("People".into()));
                rows.extend(people);
            }
        }
        if !collapsed && !self.found.is_empty() {
            rows.push(Row::Label(match self.total {
                Some(total) => format!("Messages · {}", grouped(total)).into(),
                None => "Messages".into(),
            }));
            rows.extend(self.history_note().map(Row::Note));
            rows.extend((0..self.found.len()).map(Row::Found));
        }
        if rows.len() > self.rows.len() && rows.starts_with(&self.rows) {
            let shown = self.rows.len();
            let top = self.list.logical_scroll_top();
            self.list.splice(shown..shown, rows.len() - shown);
            self.list.scroll_to(top);
            self.rows = rows;
        } else if rows != self.rows {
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
                .id(("list-label", ix))
                .role(Role::Status)
                .aria_label(label.clone())
                .child(label.to_uppercase())
                .into_any_element(),
            Some(Row::Note(note)) => div()
                .px(px(10.))
                .pb(px(8.))
                .text_size(text_px(12.5))
                .text_color(themed_rgb(tertiary()))
                .id("history-note")
                .role(Role::Status)
                .aria_label(note.clone())
                .child(note)
                .into_any_element(),
            Some(row @ Row::Person { .. }) => person_row(ix, row, self.cursor == Some(ix), cx).into_any_element(),
            Some(row @ Row::Stored { .. }) => stored_row(ix, row, self.cursor == Some(ix), cx).into_any_element(),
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
    fn render_search_line(&self, has_query: bool) -> Option<AnyElement> {
        let line = |role: Role, label: SharedString| {
            div()
                .id("search-summary")
                .role(role)
                .aria_label(label)
                .mx(px(12.))
                .mt(px(10.))
                .mb(px(6.))
                .px(px(10.))
                .min_h(px(28.))
                .flex()
                .flex_col()
                .justify_center()
                .text_size(text_px(12.5))
        };
        if let Some(error) = &self.query_error {
            return Some(
                line(Role::Alert, error.message.clone().into())
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_color(themed_rgb(tertiary()))
                            .child(pointed_out(&self.query_text, error)),
                    )
                    .child(div().text_color(themed_rgb(PRIMARY)).child(error.message.clone()))
                    .into_any_element(),
            );
        }
        (has_query && !self.description.is_empty()).then(|| {
            line(Role::Status, self.description.clone())
                .text_color(themed_rgb(tertiary()))
                .child(div().truncate().child(self.description.clone()))
                .into_any_element()
        })
    }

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
        let has_query = self.has_query(cx);
        let picking = self.search.read(cx).is_picking();
        let search_line = self.render_search_line(has_query);
        let window_width = f32::from(window.viewport_size().width) / zoom();
        let wide = store.settings().sidebar_in(window_width) >= WIDE_FROM;
        let empty = self.rows.is_empty();
        let wrong = self.query_error.is_some();

        div()
            .track_focus(&self.within)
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
            .child(self.search.clone())
            .when(!picking, |el| el.child(match search_line {
                Some(line) => line,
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
            .child(if empty && wrong {
                div().flex_1().into_any_element()
            } else if empty {
                let state = if has_query {
                    let nothing = "No chat or message matches your search.";
                    EmptyState::new("sidebar-no-results", "Nothing found")
                        .description(match self.history_note() {
                            Some(note) => format!("{nothing} {note}"),
                            None => nothing.to_string(),
                        })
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
            }))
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
    fn new(found: &FoundMessage, terms: &[&str]) -> Self {
        Self {
            chat: found.chat.clone().into(),
            wire_id: found.wire_id.clone(),
            sender: found.sender.label(),
            sent_at: local_time(found.ts),
            snippet: if found.text.is_empty() {
                excerpt(&found.media.summary().unwrap_or_default(), &[])
            } else {
                excerpt(&found.text, terms)
            },
        }
    }
}

fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut shown = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    shown
}

fn result_row(id: SharedString, label: String, cursor: bool) -> Stateful<Div> {
    pressable(div().id(id), Role::Button, label)
        .w_full()
        .px(px(10.))
        .rounded(px(9.))
        .flex()
        .items_center()
        .gap(px(12.))
        .cursor_pointer()
        .when(cursor, |el| el.bg(themed_rgb(FOCUS)))
        .when(!cursor, |el| el.hover(|style| style.bg(themed_rgb(HOVER))))
}

fn person_row(ix: usize, row: Row, cursor: bool, cx: &mut Context<Sidebar>) -> impl IntoElement {
    let (jid, name) = match &row {
        Row::Person { jid, name } => (jid.clone(), name.clone()),
        _ => Default::default(),
    };
    result_row(format!("person-{ix}").into(), format!("Start a chat with {name}"), cursor)
        .h(px(ROW_HEIGHT))
        .on_click(cx.listener(move |this, _, window, cx| this.open_row(row.clone(), window, cx)))
        .child(avatar(initials(&name), tint_for(&jid), 38.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(div().truncate().text_size(text_px(14.)).font_weight(FontWeight::MEDIUM).child(name))
                .child(
                    div()
                        .truncate()
                        .text_size(text_px(13.))
                        .text_color(themed_rgb(tertiary()))
                        .child(phone_label(&jid)),
                ),
        )
}

fn stored_row(ix: usize, row: Row, cursor: bool, cx: &mut Context<Sidebar>) -> impl IntoElement {
    let (text, name) = match &row {
        Row::Stored { text, name } => (text.clone(), name.clone()),
        _ => Default::default(),
    };
    let saved = !name.is_empty();
    let title = if saved { name } else { text.clone() };
    let forgotten = text.clone();
    result_row(format!("stored-{ix}").into(), format!("Search for {title}"), cursor)
        .py(px(5.))
        .pr(px(4.))
        .when(saved, |el| el.aria_description(text.clone()))
        .on_click(cx.listener(move |this, _, window, cx| this.open_row(row.clone(), window, cx)))
        .child(icon(if saved { "bookmark" } else { "clock" }, 16., tertiary()))
        .child(div().flex_1().min_w(px(0.)).truncate().child(title.clone()))
        .when(saved, |el| {
            el.child(
                div()
                    .max_w(relative(0.45))
                    .truncate()
                    .text_size(text_px(12.))
                    .text_color(themed_rgb(tertiary()))
                    .child(text),
            )
        })
        .child(
            pressable(
                div().id(SharedString::from(format!("forget-{ix}"))),
                Role::Button,
                format!("Remove the search {title}"),
            )
            .size(px(28.))
            .flex_none()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.forget(&forgotten, cx);
            }))
            .child(icon("close", 14., tertiary())),
        )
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
    .aria_description(found.snippet.text.clone())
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
    .on_click(cx.listener(move |this, _, window, cx| this.open_row(Row::Found(at), window, cx)))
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
                    .child(div().truncate().child(marked(&format!("{}: ", found.sender), &found.snippet))),
            ),
    )
}

fn marked(before: &str, shown: &Excerpt) -> StyledText {
    let mark = HighlightStyle {
        color: Some(themed_rgb(ON_ACCENT).into()),
        background_color: Some(themed_rgb(0x8c8c8c).into()),
        ..Default::default()
    };
    StyledText::new(format!("{before}{}", shown.text)).with_highlights(
        shown
            .marks
            .iter()
            .map(|range| (range.start + before.len()..range.end + before.len(), mark)),
    )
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

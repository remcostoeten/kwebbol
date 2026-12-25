use std::ops::Range;

use gpui_kit::component::FocusTrapElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::images::{Fit, picture};
use crate::palette::px;
use crate::palette::*;
use crate::stickers::Sticker;
use crate::store::Store;
use crate::ui::parts::{icon, text_button};

const COLUMNS: usize = 4;
const CELL: f32 = 84.;
const VISIBLE_ROWS: f32 = 4.;
const PADDING: f32 = 8.;
const BORDER: f32 = 1.;

pub enum StickerEvent {
    Picked(SharedString),
    Closed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Recent,
    Favorites,
}

struct Cell {
    ix: usize,
    path: Option<SharedString>,
    favorite: bool,
}

pub struct StickerPicker {
    store: Entity<Store>,
    tab: Option<Tab>,
    selected: usize,
    revision: u64,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    trap: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<StickerEvent> for StickerPicker {}

impl StickerPicker {
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.trap.contains_focused(window, cx)
    }

    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&store, |this, store, cx| {
            let revision = store.read(cx).stickers().revision;
            if this.revision != revision {
                this.revision = revision;
                cx.notify();
            }
        });
        let focus = cx.focus_handle().tab_stop(true).tab_index(0);
        window.focus(&focus, cx);
        store.update(cx, |store, cx| store.open_stickers(cx));
        let revision = store.read(cx).stickers().revision;
        Self {
            store,
            tab: None,
            selected: 0,
            revision,
            scroll: UniformListScrollHandle::new(),
            focus,
            trap: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    fn tab(&self, cx: &App) -> Tab {
        let shelf = self.store.read(cx).stickers();
        self.tab
            .unwrap_or(if shelf.recent.is_empty() && !shelf.favorites.is_empty() {
                Tab::Favorites
            } else {
                Tab::Recent
            })
    }

    fn shown<'a>(&self, cx: &'a App) -> &'a [Sticker] {
        let tab = self.tab(cx);
        let shelf = self.store.read(cx).stickers();
        match tab {
            Tab::Recent => &shelf.recent,
            Tab::Favorites => &shelf.favorites,
        }
    }

    fn choose_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = Some(tab);
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        let path = self
            .shown(cx)
            .get(ix)
            .and_then(|sticker| sticker.path.clone());
        if let Some(path) = path {
            cx.emit(StickerEvent::Picked(path.into()));
        }
    }

    fn toggle_favorite(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((sha, favorite)) = self
            .shown(cx)
            .get(ix)
            .map(|sticker| (sticker.file.sha.clone(), !sticker.favorite))
        else {
            return;
        };
        self.store
            .update(cx, |store, _| store.set_favorite_sticker(sha, favorite));
    }

    fn on_grid_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.shown(cx).len();
        let last = count.saturating_sub(1);
        let selected = self.selected.min(last);
        match event.keystroke.key.as_str() {
            "left" => self.selected = selected.saturating_sub(1),
            "right" => self.selected = (selected + 1).min(last),
            "up" => self.selected = selected.checked_sub(COLUMNS).unwrap_or(selected),
            "down" => {
                self.selected = if selected + COLUMNS < count {
                    selected + COLUMNS
                } else {
                    selected
                }
            }
            "enter" | "space" => self.pick(selected, cx),
            "f" if !event.keystroke.modifiers.modified() => self.toggle_favorite(selected, cx),
            _ => return,
        }
        self.scroll
            .scroll_to_item(self.selected / COLUMNS, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        range
            .map(|row| {
                let cells: Vec<Cell> = self
                    .shown(cx)
                    .iter()
                    .enumerate()
                    .skip(row * COLUMNS)
                    .take(COLUMNS)
                    .map(|(ix, sticker)| Cell {
                        ix,
                        path: sticker.path.clone().map(SharedString::from),
                        favorite: sticker.favorite,
                    })
                    .collect();
                div()
                    .id(("sticker-row", row))
                    .role(Role::Row)
                    .h(px(CELL))
                    .flex()
                    .children(
                        cells
                            .into_iter()
                            .map(|cell| self.render_cell(cell, window, cx)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn render_cell(&self, cell: Cell, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let Cell { ix, path, favorite } = cell;
        let selected = ix == self.selected;
        let group = SharedString::from(format!("sticker-{ix}"));
        let shown = match path.and_then(|path| picture(&path, Fit::Avatar, window, cx)) {
            Some(image) => img(image)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(icon("sticker", 24., tertiary()))
                .into_any_element(),
        };
        let label = format!(
            "Sticker {}{}",
            ix + 1,
            if favorite { ", favourite" } else { "" }
        );
        let toggle = if favorite {
            "Remove from favourite stickers"
        } else {
            "Add to favourite stickers"
        };
        div()
            .id(("sticker", ix))
            .group(group.clone())
            .role(Role::GridCell)
            .aria_label(SharedString::from(label))
            .aria_selected(selected)
            .relative()
            .size(px(CELL))
            .flex_none()
            .p(px(6.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(selected, |el| el.bg(themed_rgb(FOCUS)))
            .when(!selected, |el| {
                el.hover(|style| style.bg(themed_rgb(MENU_HOVER)))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.pick(ix, cx)))
            .child(shown)
            .child(
                div()
                    .id(("sticker-favourite", ix))
                    .role(Role::Button)
                    .aria_label(toggle)
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .size(px(22.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(themed_rgb(MENU))
                    .when(!favorite && !selected, |el| el.opacity(0.))
                    .group_hover(group, |style| style.opacity(1.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_favorite(ix, cx);
                    }))
                    .child(icon(
                        if favorite { "heart-filled" } else { "heart" },
                        13.,
                        SECONDARY,
                    )),
            )
    }
}

impl Render for StickerPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.tab(cx);
        let count = self.shown(cx).len();
        let rows = count.div_ceil(COLUMNS);
        let height = px(CELL * VISIBLE_ROWS);
        let empty = match tab {
            Tab::Recent => "Stickers you send show up here.",
            Tab::Favorites => "Save a sticker from a chat with the heart.",
        };
        div()
            .id("sticker-picker")
            .role(Role::Dialog)
            .aria_label("Stickers")
            .absolute()
            .bottom(relative(1.))
            .right(px(0.))
            .mb(px(8.))
            .w(px(CELL * COLUMNS as f32 + 2. * (PADDING + BORDER)))
            .occlude()
            .p(px(PADDING))
            .rounded(px(10.))
            .bg(themed_rgb(MENU))
            .border_1()
            .border_color(themed_rgb(MENU_LINE))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(StickerEvent::Closed)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(StickerEvent::Closed);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        text_button("stickers-recent", "Recent", tab == Tab::Recent).on_click(
                            cx.listener(|this, _, _, cx| this.choose_tab(Tab::Recent, cx)),
                        ),
                    )
                    .child(
                        text_button("stickers-favourite", "Favourites", tab == Tab::Favorites)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.choose_tab(Tab::Favorites, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sticker-grid")
                    .role(Role::Grid)
                    .aria_label("Stickers")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_grid_key))
                    .h(height)
                    .when(count == 0, |el| {
                        el.flex()
                            .items_center()
                            .justify_center()
                            .px(px(16.))
                            .text_center()
                            .text_color(themed_rgb(tertiary()))
                            .child(empty)
                    })
                    .when(count > 0, |el| {
                        el.child(
                            uniform_list(
                                "sticker-rows",
                                rows,
                                cx.processor(|this, range: Range<usize>, window, cx| {
                                    this.render_rows(range, window, cx)
                                }),
                            )
                            .track_scroll(&self.scroll)
                            .size_full(),
                        )
                    }),
            )
            .child(
                div()
                    .px(px(4.))
                    .text_size(text_px(11.5))
                    .text_color(themed_rgb(tertiary()))
                    .child("F adds or removes a favourite"),
            )
            .focus_trap("sticker-trap", &self.trap)
    }
}

use std::ops::Range;

use gpui_kit::component::input::{
    Enter, Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveLeft, MoveRight, MoveUp, OutdentInline,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::emoji::{COLUMNS, Direction, Grid, GridRow};
use crate::palette::px;
use crate::palette::*;
use crate::ui::parts::icon;

pub const EMOJI_FONT: &str = if cfg!(target_os = "macos") {
    "Apple Color Emoji"
} else if cfg!(target_os = "windows") {
    "Segoe UI Emoji"
} else {
    "Noto Color Emoji"
};
const CELL: f32 = 36.;
const VISIBLE_ROWS: f32 = 8.;
const PADDING: f32 = 8.;
const BORDER: f32 = 1.;

pub enum PickerEvent {
    Picked(&'static str),
    Closed,
}

pub struct EmojiPicker {
    search: Entity<InputState>,
    recent: Vec<String>,
    grid: Grid,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<PickerEvent> for EmojiPicker {}

impl EmojiPicker {
    pub fn new(recent: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search emoji"));
        let subscription = cx.subscribe_in(&search, window, |this, search, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.grid = Grid::new(&search.read(cx).value(), &this.recent);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        search.update(cx, |state, cx| state.focus(window, cx));
        Self {
            search,
            grid: Grid::new("", &recent),
            recent,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        }
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).focus_handle(cx).is_focused(window)
    }

    fn step(&mut self, direction: Direction, cx: &mut Context<Self>) {
        self.grid.step(direction);
        let (row, _) = self.grid.position();
        let below_heading = row > 0 && matches!(self.grid.rows().get(row - 1), Some(GridRow::Heading(_)));
        let shown = if below_heading && direction != Direction::Down { row - 1 } else { row };
        self.scroll.scroll_to_item(shown, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        if let Some(emoji) = self.grid.selected() {
            cx.emit(PickerEvent::Picked(emoji.glyph));
        }
        cx.stop_propagation();
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (selected_row, selected_column) = self.grid.position();
        range
            .filter_map(|ix| self.grid.rows().get(ix).map(|row| (ix, row)))
            .map(|(ix, row)| match row {
                GridRow::Heading(title) => div()
                    .h(px(CELL))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .text_size(text_px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(themed_rgb(tertiary()))
                    .child(*title)
                    .into_any_element(),
                GridRow::Cells(cells) => div()
                    .id(("emoji-row", ix))
                    .role(Role::Row)
                    .h(px(CELL))
                    .flex()
                    .children(cells.iter().enumerate().map(|(column, emoji)| {
                        let selected = (ix, column) == (selected_row, selected_column);
                        let glyph = emoji.glyph;
                        div()
                            .id(("emoji", ix * COLUMNS + column))
                            .role(Role::GridCell)
                            .aria_label(emoji.label)
                            .aria_selected(selected)
                            .size(px(CELL))
                            .flex_none()
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(text_px(19.))
                            .font_family(EMOJI_FONT)
                            .cursor_pointer()
                            .when(selected, |el| el.bg(themed_rgb(FOCUS)))
                            .when(!selected, |el| el.hover(|style| style.bg(themed_rgb(MENU_HOVER))))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(PickerEvent::Picked(glyph))))
                            .child(glyph)
                    }))
                    .into_any_element(),
            })
            .collect()
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.grid.rows().len();
        let list_height = px(CELL * VISIBLE_ROWS);
        div()
            .id("emoji-picker")
            .role(Role::Dialog)
            .aria_label("Emoji")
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
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Closed)))
            .capture_action(cx.listener(|this, _: &MoveLeft, _, cx| this.step(Direction::Left, cx)))
            .capture_action(cx.listener(|this, _: &MoveRight, _, cx| this.step(Direction::Right, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(Direction::Up, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(Direction::Down, cx)))
            .capture_action(cx.listener(|this, _: &Enter, _, cx| this.pick(cx)))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.emit(PickerEvent::Closed);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|_, _: &IndentInline, _, cx| cx.stop_propagation()))
            .capture_action(cx.listener(|_, _: &OutdentInline, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .h(px(34.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(themed_rgb(FIELD))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("search", 15., SECONDARY))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&self.search).appearance(false).text_size(text_px(13.5))),
                    ),
            )
            .child(if rows == 0 {
                div()
                    .h(list_height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(themed_rgb(tertiary()))
                    .child("No emoji found")
                    .into_any_element()
            } else {
                div()
                    .id("emoji-grid")
                    .role(Role::Grid)
                    .aria_label("Emoji")
                    .h(list_height)
                    .child(
                        uniform_list(
                            "emoji-rows",
                            rows,
                            cx.processor(|this, range: Range<usize>, _, cx| this.render_rows(range, cx)),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .into_any_element()
            })
    }
}

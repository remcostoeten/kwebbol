use std::ops::Range;

use gpui_kit::component::input::{
    Backspace, Enter, Escape, IndentInline, InlineToken, Input, InputContent, InputEvent, InputState, MoveDown,
    MoveLeft, MoveRight, MoveUp,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::model::today;
use crate::palette::px;
use crate::palette::*;
use crate::search::labels;
use crate::searches::save;
use crate::settings::MAIN_KEY;
use crate::store::Store;
use crate::suggest::{Choice, Names, menu, suggest};
use crate::ui::parts::{icon, kbd, pressable, text_button};

pub enum SearchFieldEvent {
    Changed,
    Focused,
    Enter { keep: bool },
}

struct Picker {
    title: &'static str,
    range: Range<usize>,
    choices: Vec<Choice>,
    selected: usize,
    finishes: bool,
}

pub struct SearchField {
    store: Entity<Store>,
    input: Entity<InputState>,
    picker: Option<Picker>,
    dismissed: Option<usize>,
    naming: Option<(Entity<InputState>, Subscription)>,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<SearchFieldEvent> for SearchField {}

impl SearchField {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats and messages"));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => this.on_change(cx),
            InputEvent::PressEnter { secondary, .. } => cx.emit(SearchFieldEvent::Enter { keep: *secondary }),
            InputEvent::Focus => cx.emit(SearchFieldEvent::Focused),
            InputEvent::Blur => {
                this.picker = None;
                cx.notify();
            }
        });
        Self {
            store,
            input,
            picker: None,
            dismissed: None,
            naming: None,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        }
    }

    pub fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    pub fn is_picking(&self) -> bool {
        self.picker.is_some()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /**
     * @name focus_all
     * @description Puts the cursor in the field with its text selected. When the field already has the focus, opens the list of filters.
     *
     * @example
     * field.focus_all(window, cx);
     */
    pub fn focus_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_focused(window, cx) {
            self.toggle_menu(window, cx);
            return;
        }
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = if text.is_empty() { String::new() } else { format!("{} ", text.trim()) };
        self.input.update(cx, |input, cx| {
            let end = text.len();
            input.set_value(text, window, cx);
            input.set_selected_range(end..end, cx);
        });
        self.naming = None;
        self.on_change(cx);
    }

    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_selected_range(range, cx));
    }

    /**
     * @name start_naming
     * @description Asks for a name to keep the current search under.
     *
     * @example
     * field.start_naming(window, cx);
     */
    pub fn start_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        if text.trim().is_empty() {
            return;
        }
        let name = self.saved_name(cx).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Name of this search").default_value(name));
        let events = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.finish_naming(window, cx);
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.picker = None;
        self.naming = Some((input, events));
        cx.notify();
    }

    fn finish_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.naming.as_ref().map(|(input, _)| input.read(cx).value().to_string()) else {
            return;
        };
        if name.trim().is_empty() {
            return;
        }
        let text = self.text(cx);
        self.store
            .update(cx, |store, cx| store.change_searches(|searches| save(searches, &text, &name), cx));
        self.stop_naming(window, cx);
    }

    fn stop_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.naming = None;
        self.focus(window, cx);
        cx.notify();
    }

    fn saved_name(&self, cx: &App) -> Option<String> {
        let text = self.text(cx);
        self.store
            .read(cx)
            .searches()
            .iter()
            .find(|search| !search.name.is_empty() && search.text == text.trim())
            .map(|search| search.name.clone())
    }

    fn on_change(&mut self, cx: &mut Context<Self>) {
        self.show_labels(cx);
        self.show_values(cx);
        cx.emit(SearchFieldEvent::Changed);
        cx.notify();
    }

    fn show_labels(&self, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            let text = input.value();
            let selected = input.selected_range();
            let cuts = |range: &Range<usize>| {
                [selected.start, selected.end]
                    .into_iter()
                    .any(|at| range.start < at && at < range.end)
            };
            let content = labels(&text)
                .into_iter()
                .filter(|label| !cuts(&label.range))
                .fold(InputContent::new(text.clone()), |content, label| {
                    let typed = text[label.range.clone()].to_string();
                    let token = InlineToken::new(typed.clone(), typed).with_label(label.name);
                    content.clone().with_token(label.range, token).unwrap_or(content)
                });
            if let Err(error) = input.set_tokens(content, cx) {
                eprintln!("could not show the filters as labels: {error}");
            }
        });
    }

    fn show_values(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let input = self.input.read(cx);
            (input.value(), input.cursor())
        };
        let store = self.store.read(cx);
        let names = || Names {
            chats: store.chat_names(),
            private: store.private_names(),
            people: store.people_names(),
        };
        let found = suggest(&text, cursor, names, today());
        let start = found.as_ref().map(|found| found.range.start);
        if start.is_none() || self.dismissed != start {
            self.dismissed = None;
            self.picker = found.map(|found| Picker {
                title: "Values",
                range: found.range,
                choices: found.choices,
                selected: 0,
                finishes: true,
            });
            self.scroll.scroll_to_item(0);
        }
    }

    pub fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        self.naming = None;
        self.picker = match self.picker.take() {
            Some(_) => None,
            None => {
                let cursor = self.input.read(cx).cursor();
                self.scroll.scroll_to_item(0);
                Some(Picker {
                    title: "Filters",
                    range: cursor..cursor,
                    choices: menu(),
                    selected: 0,
                    finishes: false,
                })
            }
        };
        cx.notify();
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let count = picker.choices.len();
        picker.selected = (picker.selected + if down { 1 } else { count - 1 }) % count;
        self.scroll.scroll_to_item(picker.selected);
        cx.stop_propagation();
        cx.notify();
    }

    fn pick(&mut self, ix: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        cx.stop_propagation();
        let Some(choice) = picker.choices.get(ix.unwrap_or(picker.selected)) else {
            return;
        };
        let text = self.text(cx);
        let before = text[..picker.range.start].chars().next_back();
        let apart = picker.finishes || before.is_none_or(|ch| ch.is_whitespace() || matches!(ch, '(' | '-'));
        let insert = format!(
            "{}{}{}",
            if apart { "" } else { " " },
            choice.insert,
            if picker.finishes { " " } else { "" }
        );
        let mut range = picker.range;
        if picker.finishes && text[range.end..].starts_with(' ') {
            range.end += 1;
        }
        self.replace(range, &insert, window, cx);
        self.focus(window, cx);
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = self.picker.take() {
            self.dismissed = picker.finishes.then_some(picker.range.start);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn replace(&self, range: Range<usize>, insert: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            let text = input.value();
            let start = text[..range.start].encode_utf16().count();
            let end = start + text[range.clone()].encode_utf16().count();
            input.replace_text_in_range(Some(start..end), insert, window, cx);
            let cursor = range.start + insert.len();
            input.set_selected_range(cursor..cursor, cx);
        });
    }

    fn selected_label(&self, cx: &App) -> Option<Range<usize>> {
        let input = self.input.read(cx);
        let selected = input.selected_range();
        input
            .tokens()
            .iter()
            .map(|label| label.range())
            .find(|range| *range == selected)
    }

    fn find_label(&self, cx: &App, fits: impl Fn(&Range<usize>, usize) -> bool) -> Option<Range<usize>> {
        let input = self.input.read(cx);
        if !input.selected_range().is_empty() {
            return None;
        }
        let cursor = input.cursor();
        input
            .tokens()
            .iter()
            .map(|label| label.range())
            .find(|range| fits(range, cursor))
    }

    fn on_backspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut range) = self.selected_label(cx) {
            cx.stop_propagation();
            if self.text(cx)[range.end..].starts_with(' ') {
                range.end += 1;
            }
            self.replace(range, "", window, cx);
            return;
        }
        let text = self.text(cx);
        let before = self.find_label(cx, |range, cursor| {
            range.end == cursor || (range.end + 1 == cursor && text[range.end..].starts_with(' '))
        });
        if let Some(range) = before {
            cx.stop_propagation();
            self.select(range, cx);
        }
    }

    fn on_left(&mut self, cx: &mut Context<Self>) {
        if let Some(range) = self.selected_label(cx) {
            cx.stop_propagation();
            self.select(range.start..range.start, cx);
        } else if let Some(range) = self.find_label(cx, |range, cursor| range.end == cursor) {
            cx.stop_propagation();
            self.select(range, cx);
        }
    }

    fn on_right(&mut self, cx: &mut Context<Self>) {
        if let Some(range) = self.selected_label(cx) {
            cx.stop_propagation();
            self.select(range.end..range.end, cx);
        } else if let Some(range) = self.find_label(cx, |range, cursor| range.start == cursor) {
            cx.stop_propagation();
            self.select(range, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.key != "-" || keystroke.modifiers.modified() {
            return;
        }
        let Some(range) = self.selected_label(cx) else {
            return;
        };
        cx.stop_propagation();
        let text = self.text(cx);
        let typed = &text[range.clone()];
        if typed.to_lowercase().starts_with("sort:") {
            return;
        }
        let changed = match typed.strip_prefix('-') {
            Some(included) => included.to_string(),
            None => format!("-{typed}"),
        };
        let start = range.start;
        self.replace(range, &changed, window, cx);
        self.select(start..start + changed.len(), cx);
    }

    fn render_naming(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .mx(px(12.))
            .mt(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.stop_naming(window, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .bg(themed_rgb(FIELD))
                    .flex()
                    .items_center()
                    .child(
                        Input::new(input)
                            .appearance(false)
                            .aria_label("Name of this search")
                            .text_size(text_px(13.5)),
                    ),
            )
            .child(
                text_button("save-search-name", "Save", true)
                    .on_click(cx.listener(|this, _, window, cx| this.finish_naming(window, cx))),
            )
    }

    fn render_picker(&self, picker: &Picker, cx: &mut Context<Self>) -> impl IntoElement {
        let count = picker.choices.len();
        let chosen = &picker.choices[picker.selected.min(count - 1)];
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .px(px(12.))
            .pb(px(12.))
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(
                div()
                    .id("search-choice")
                    .role(Role::Status)
                    .aria_label(format!("{}, {} of {count}. {}", chosen.title, picker.selected + 1, chosen.note))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .pt(px(12.))
                    .pb(px(6.))
                    .text_size(text_px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(themed_rgb(tertiary()))
                    .child(picker.title.to_uppercase())
                    .child(kbd("Tab")),
            )
            .child(
                div()
                    .id("search-choices")
                    .role(Role::ListBox)
                    .aria_label(picker.title)
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(picker.choices.iter().enumerate().map(|(ix, choice)| {
                        let selected = ix == picker.selected;
                        div()
                            .id(("search-choice", ix))
                            .role(Role::ListBoxOption)
                            .aria_label(choice.title.clone())
                            .aria_description(choice.note.clone())
                            .aria_selected(selected)
                            .aria_position_in_set(ix + 1)
                            .aria_size_of_set(count)
                            .flex_none()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .when(selected, |el| el.bg(themed_rgb(FOCUS)))
                            .when(!selected, |el| el.hover(|style| style.bg(themed_rgb(HOVER))))
                            .on_click(cx.listener(move |this, _, window, cx| this.pick(Some(ix), window, cx)))
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(relative(if choice.note.is_empty() { 1. } else { 0.7 }))
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(choice.title.clone()),
                            )
                            .when(!choice.note.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_right()
                                        .text_size(text_px(12.))
                                        .text_color(themed_rgb(tertiary()))
                                        .child(choice.note.clone()),
                                )
                            })
                    })),
            )
    }
}

fn label_view(token: &gpui_kit::component::input::InlineTokenContext) -> impl IntoElement + use<> {
    let (fill, ink) = if token.is_selected() { (ACCENT, ON_ACCENT) } else { (NEST, PRIMARY) };
    div()
        .h(token.line_height())
        .max_w(token.available_width())
        .px(px(6.))
        .rounded(px(5.))
        .bg(themed_rgb(fill))
        .text_color(themed_rgb(ink))
        .flex()
        .items_center()
        .child(div().min_w(px(0.)).truncate().child(token.token().label().clone()))
}

impl Render for SearchField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let typed = !self.input.read(cx).value().trim().is_empty();
        let saved = typed && self.saved_name(cx).is_some();
        let menu_open = self.picker.as_ref().is_some_and(|picker| !picker.finishes);
        div()
            .flex()
            .flex_col()
            .when(self.picker.is_some(), |el| el.flex_1().min_h(px(0.)))
            .child(
                div()
                    .mx(px(12.))
                    .h(px(36.))
                    .flex_none()
                    .pl(px(10.))
                    .pr(px(4.))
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
                            .capture_key_down(cx.listener(Self::on_key))
                            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
                            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
                            .capture_action(cx.listener(|this, _: &Enter, window, cx| this.pick(None, window, cx)))
                            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.pick(None, window, cx)))
                            .capture_action(cx.listener(|this, _: &Escape, _, cx| this.close_picker(cx)))
                            .capture_action(cx.listener(|this, _: &Backspace, window, cx| this.on_backspace(window, cx)))
                            .capture_action(cx.listener(|this, _: &MoveLeft, _, cx| this.on_left(cx)))
                            .capture_action(cx.listener(|this, _: &MoveRight, _, cx| this.on_right(cx)))
                            .child(
                                Input::new(&self.input)
                                    .appearance(false)
                                    .aria_label("Search chats and messages")
                                    .text_size(text_px(13.5))
                                    .token(|token, _, _| label_view(token)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .when(!typed, |el| el.child(kbd(format!("{MAIN_KEY} K"))))
                            .when(typed, |el| {
                                el.child(
                                    field_button("save-search", "bookmark", if saved { "Rename saved search" } else { "Save this search" }, saved)
                                        .on_click(cx.listener(|this, _, window, cx| this.start_naming(window, cx))),
                                )
                            })
                            .child(
                                field_button("search-filters", "filter", "Add a filter", menu_open)
                                    .aria_expanded(menu_open)
                                    .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(window, cx))),
                            ),
                    ),
            )
            .when_some(self.naming.as_ref().map(|(input, _)| input.clone()), |el, input| {
                el.child(self.render_naming(&input, cx))
            })
            .when_some(self.picker.as_ref(), |el, picker| el.child(self.render_picker(picker, cx)))
    }
}

fn field_button(id: &'static str, glyph: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
    pressable(div().id(id), Role::Button, label)
        .size(px(28.))
        .flex_none()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(on, |el| el.bg(themed_rgb(NEST)))
        .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(icon(glyph, 16., if on { STRONG } else { SECONDARY }))
}

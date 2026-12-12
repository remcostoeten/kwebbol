use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::px;
use crate::palette::*;

const SCROLL_STEP: f32 = 64.;

/**
 * @name page
 * @description A full view in place of the open chat, with a title bar and scrolling content.
 *
 * @example
 * page("Settings", None, close_button, &self.scroll, content)
 */
pub fn page(
    title: &'static str,
    note: Option<SharedString>,
    actions: impl IntoElement,
    scroll: &ScrollHandle,
    content: impl IntoElement,
) -> Div {
    div().size_full().pb(px(8.)).pr(px(8.)).child(
        div()
            .id("page")
            .role(Role::Group)
            .aria_label(title)
            .size_full()
            .rounded(px(10.))
            .bg(themed_rgb(SHEET))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .h(px(64.))
                    .px(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(themed_rgb(LINE))
                    .child(heading("page-title", 1, title))
                    .when_some(note, |el, note| {
                        el.child(div().text_size(text_px(12.5)).text_color(themed_rgb(tertiary())).child(note))
                    })
                    .child(div().flex_1())
                    .child(actions),
            )
            .child(
                div()
                    .id("page-content")
                    .track_scroll(scroll)
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(28.))
                    .py(px(22.))
                    .child(content),
            ),
    )
}

/**
 * @name heading
 * @description A section title that screen readers announce as a heading.
 *
 * @example
 * heading("shortcuts", 2, "Shortcuts")
 */
pub fn heading(id: &'static str, level: usize, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Heading)
        .aria_level(level)
        .aria_label(label)
        .text_size(text_px(16.))
        .font_weight(FontWeight(650.))
        .child(label)
}

/**
 * @name scroll_with_arrows
 * @description Scrolls a page with the up and down arrows, or to its ends with Shift. Returns whether the key was used.
 *
 * @example
 * if scroll_with_arrows(&self.scroll, event) { cx.notify(); }
 */
pub fn scroll_with_arrows(scroll: &ScrollHandle, event: &KeyDownEvent) -> bool {
    let direction = match event.keystroke.key.as_str() {
        "up" => -1.,
        "down" => 1.,
        _ => return false,
    };
    let lowest = scroll.max_offset().y;
    let distance = if event.keystroke.modifiers.shift { lowest } else { px(SCROLL_STEP) };
    let offset = scroll.offset();
    scroll.set_offset(point(offset.x, (offset.y - distance * direction).clamp(-lowest, px(0.))));
    true
}

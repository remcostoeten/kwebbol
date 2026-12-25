use gpui_empty_states::EmptyStateColors;
use gpui_kit::*;

use crate::assets::icon_path;
use crate::model::{Delivery, Tint};
use crate::palette::px;
use crate::palette::*;

pub fn icon(name: &str, size: f32, color: u32) -> Svg {
    svg()
        .path(icon_path(name))
        .size(px(size))
        .flex_none()
        .text_color(themed_rgb(color))
}

pub fn tick(delivery: Delivery) -> Svg {
    let (name, color) = match delivery {
        Delivery::Pending => ("one", PENDING_TICK),
        Delivery::Failed => ("close", SECONDARY),
        Delivery::Sent => ("one", tertiary()),
        Delivery::Delivered => ("two", tertiary()),
        Delivery::Read => ("two", STRONG),
    };
    svg()
        .path(icon_path(name))
        .w(px(16.))
        .h(px(11.))
        .flex_none()
        .text_color(themed_rgb(color))
}

pub fn avatar(initials: SharedString, tint: Tint, size: f32) -> Div {
    let (fill, ink) = tint_colors(tint);
    div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .bg(fill)
        .text_color(ink)
        .flex()
        .items_center()
        .justify_center()
        .text_size(text_px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initials)
}

pub fn kbd(label: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .h(px(18.))
        .rounded(px(5.))
        .bg(themed_rgb(KBD))
        .text_color(themed_rgb(SECONDARY))
        .text_size(text_px(11.))
        .line_height(text_px(18.))
        .child(label.into())
}

/**
 * @name pressable
 * @description Gives a clickable element a screen reader role and name, and makes it reachable with Tab.
 *
 * @example
 * pressable(div().id("send"), Role::Button, "Send message").on_click(send);
 */
pub fn pressable(element: Stateful<Div>, role: Role, label: impl Into<SharedString>) -> Stateful<Div> {
    element
        .role(role)
        .aria_label(label)
        .focusable()
        .tab_index(0)
        .focus_visible(|style| style.bg(themed_rgb(FOCUS)))
}

/**
 * @name text_button
 * @description A button with a text label, filled with the accent colour when it is the main action.
 *
 * @example
 * text_button("answer", "Answer", true).on_click(answer);
 */
pub fn text_button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    let label = label.into();
    let (fill, ink) = if primary { (ACCENT, ON_ACCENT) } else { (FILE_ICON, PRIMARY) };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_index(0)
        .flex_none()
        .h(px(32.))
        .px(px(12.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .bg(themed_rgb(fill))
        .text_color(themed_rgb(ink))
        .hover(|style| style.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG)))
        .focus_visible(|style| style.bg(themed_rgb(FOCUS)).text_color(themed_rgb(STRONG)))
        .child(label)
}

/**
 * @name window_button
 * @description A minimize, maximize or close button that does not start a window drag when pressed.
 *
 * @example
 * window_button("minimize", "Minimize").on_click(|_, window, _| window.minimize_window());
 */
pub fn window_button(name: &'static str, label: &'static str) -> Stateful<Div> {
    pressable(div().id(name), Role::Button, label)
        .w(px(34.))
        .h(px(26.))
        .flex_none()
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(ICON_HOVER)))
        .active(|style| style.bg(themed_rgb(FOCUS)))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(icon(name, 16., SECONDARY))
}

pub fn icon_button(id: impl Into<ElementId>, name: &str, size: f32, pressed: bool) -> Stateful<Div> {
    let (bg, fg) = if pressed { (NEST, STRONG) } else { (0, SECONDARY) };
    let label = match name {
        "compose" => "New chat",
        "close" => "Close",
        "search" => "Search this chat",
        "more" => "More options",
        "plus" => "Attach a file, poll, contact or location",
        "emoji" => "Choose an emoji",
        "sticker" => "Send a sticker",
        "send" => "Send message",
        "mic" => "Record a voice note",
        "phone" => "Call",
        "status" => "New status",
        "settings" => "Settings",
        "trash" => "Delete",
        "play" => "Play",
        "pause" => "Pause",
        _ => "Action",
    };
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_index(0)
        .focus_visible(|style| style.border_1().border_color(themed_rgb(STRONG)))
        .size(px(34.))
        .flex_none()
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(themed_rgb(ICON_HOVER)).text_color(themed_rgb(STRONG)))
        .active(|style| style.bg(themed_rgb(FOCUS)));
    let base = if pressed { base.bg(themed_rgb(bg)) } else { base };
    base.child(
        svg()
            .path(icon_path(name))
            .size(px(size))
            .text_color(themed_rgb(fg)),
    )
}

/**
 * @name empty_colors
 * @description The empty-state palette in Kwebbol's colours, drawn on the given surface.
 *
 * @example
 * EmptyState::new("none", "No chats").colors(empty_colors(SHEET))
 */
pub fn empty_colors(surface: u32) -> EmptyStateColors {
    EmptyStateColors::new(themed_rgb(surface), themed_rgb(PRIMARY), themed_rgb(tertiary()), themed_rgb(MENU_LINE)).surface(themed_rgb(surface))
}

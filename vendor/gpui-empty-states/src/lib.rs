//! Empty states for [GPUI](https://www.gpui.rs) apps: an illustration, a title, a
//! description, actions, a help link and quick guides, in a compact or a full-page size.
//!
//! ```ignore
//! use gpui_empty_states::{EmptyState, EmptyStateAction, Illustration, IllustrationLoop};
//!
//! EmptyState::new("projects", "No projects to show")
//!     .description("Create a project or start from a template.")
//!     .illustration(Illustration::Projects)
//!     .looping(IllustrationLoop::Float)
//!     .loop_speed(1.5)
//!     .action(EmptyStateAction::new("new", "New project").on_click(|_, _, _| {}))
//!     .action(EmptyStateAction::new("templates", "Explore templates").secondary())
//! ```

mod colors;
mod illustrations;
mod image;
mod motion;
mod motions;

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnimationExt, AnyElement, App, ClickEvent, Div, ElementId, FontWeight, InteractiveElement,
    IntoElement, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, img, Pixels, px as unscaled_px, relative,
};

static SCALE_PERCENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

/// Scales every empty state, as a percentage of its normal size.
pub fn set_scale(percent: u32) {
    SCALE_PERCENT.store(percent, std::sync::atomic::Ordering::Relaxed);
}

fn px(size: f32) -> Pixels {
    unscaled_px(size * SCALE_PERCENT.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.)
}


pub use colors::EmptyStateColors;
pub use illustrations::Illustration;
pub use motion::IllustrationLoop;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The two layouts of an [`EmptyState`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmptyStateSize {
    /// A compact panel with a 16px title, for lists, tables and side panels.
    #[default]
    Md,
    /// A full page with a 24px title.
    Lg,
}

/// How the parts of an [`EmptyState`] come in, set with [`EmptyState::entrance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmptyStateEntrance {
    /// Each part fades in while it rises 6px.
    #[default]
    Rise,
    /// Each part fades in where it stands.
    Fade,
}

/// The look of an [`EmptyStateAction`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActionVariant {
    /// Filled with the foreground color.
    #[default]
    Primary,
    /// Outlined on the surface color.
    Secondary,
}

/// A button in the action row of an [`EmptyState`].
pub struct EmptyStateAction {
    id: ElementId,
    label: SharedString,
    icon: Option<AnyElement>,
    variant: ActionVariant,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl EmptyStateAction {
    /// A primary button. The id has to be unique within the empty state.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            variant: ActionVariant::Primary,
            disabled: false,
            on_click: None,
        }
    }

    /// Draws the button outlined instead of filled.
    pub fn secondary(mut self) -> Self {
        self.variant = ActionVariant::Secondary;
        self
    }

    /// Sets the variant.
    pub fn variant(mut self, variant: ActionVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Shows an element, usually a 16px icon, before the label.
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    /// Dims the button and ignores clicks.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs when the button is clicked.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// A small help link under the actions, with an info icon before it.
pub struct EmptyStateLink {
    label: SharedString,
    on_click: Option<ClickHandler>,
}

impl EmptyStateLink {
    /// A link with the given label.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            on_click: None,
        }
    }

    /// Runs when the link is clicked, for example `cx.open_url(..)`.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// A card in the quick guides grid at the bottom of an [`EmptyState`].
pub struct EmptyStateGuide {
    id: ElementId,
    label: SharedString,
    icon: Option<AnyElement>,
    on_click: Option<ClickHandler>,
}

impl EmptyStateGuide {
    /// A guide card. The id has to be unique within the empty state.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            on_click: None,
        }
    }

    /// Shows an element, usually a 14px icon, before the label.
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    /// Runs when the card is clicked.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// An empty state: illustration, title, description, actions, link and guides, in that order.
/// Every part except the title is optional. Children are added to the action row after the actions.
#[derive(IntoElement)]
pub struct EmptyState {
    id: ElementId,
    title: SharedString,
    description: Option<SharedString>,
    illustration: Option<Illustration>,
    actions: Vec<EmptyStateAction>,
    children: Vec<AnyElement>,
    link: Option<EmptyStateLink>,
    guides: Vec<EmptyStateGuide>,
    guides_title: Option<SharedString>,
    size: EmptyStateSize,
    colors: Option<EmptyStateColors>,
    entrance: Option<EmptyStateEntrance>,
    looping: Option<IllustrationLoop>,
    loop_speed: f32,
    illustration_scale: f32,
}

impl EmptyState {
    /// An empty state with a title. The id scopes the ids of its buttons and its entrance animation.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            illustration: None,
            actions: Vec::new(),
            children: Vec::new(),
            link: None,
            guides: Vec::new(),
            guides_title: None,
            size: EmptyStateSize::Md,
            colors: None,
            entrance: None,
            looping: None,
            loop_speed: 1.,
            illustration_scale: 1.,
        }
    }

    /// The muted text under the title.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The illustration above the title.
    pub fn illustration(mut self, illustration: Illustration) -> Self {
        self.illustration = Some(illustration);
        self
    }

    /// Adds a button to the action row.
    pub fn action(mut self, action: EmptyStateAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Adds several buttons to the action row.
    pub fn actions(mut self, actions: impl IntoIterator<Item = EmptyStateAction>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// The help link under the actions.
    pub fn link(mut self, link: EmptyStateLink) -> Self {
        self.link = Some(link);
        self
    }

    /// Adds a card to the quick guides grid.
    pub fn guide(mut self, guide: EmptyStateGuide) -> Self {
        self.guides.push(guide);
        self
    }

    /// Adds several cards to the quick guides grid.
    pub fn guides(mut self, guides: impl IntoIterator<Item = EmptyStateGuide>) -> Self {
        self.guides.extend(guides);
        self
    }

    /// The muted heading above the quick guides.
    pub fn guides_title(mut self, title: impl Into<SharedString>) -> Self {
        self.guides_title = Some(title.into());
        self
    }

    /// Picks the compact or the full-page layout.
    pub fn size(mut self, size: EmptyStateSize) -> Self {
        self.size = size;
        self
    }

    /// Overrides the palette. Without it, the light or dark palette follows the window appearance.
    pub fn colors(mut self, colors: EmptyStateColors) -> Self {
        self.colors = Some(colors);
        self
    }

    /// Fades each part in while it rises 6px, staggered by 40ms, the first time it is shown.
    /// `animated(true)` is `entrance(EmptyStateEntrance::Rise)`.
    pub fn animated(mut self, animated: bool) -> Self {
        self.entrance = animated.then_some(EmptyStateEntrance::Rise);
        self
    }

    /// Brings each part in with the given entrance, staggered by 40ms, the first time it is shown.
    pub fn entrance(mut self, entrance: EmptyStateEntrance) -> Self {
        self.entrance = Some(entrance);
        self
    }

    /// Keeps the illustration moving in a loop. Stays still when the system asks for reduced motion.
    pub fn looping(mut self, looping: IllustrationLoop) -> Self {
        self.looping = Some(looping);
        self
    }

    /// Plays the loop faster or slower: `2.` is twice as fast, `0.5` half as fast. Values of zero
    /// and below are ignored.
    pub fn loop_speed(mut self, speed: f32) -> Self {
        if speed > 0. {
            self.loop_speed = speed;
        }
        self
    }

    /// Draws the illustration larger or smaller than its own size: `1.5` is one and a half times
    /// as large. Values of zero and below are ignored.
    pub fn illustration_scale(mut self, scale: f32) -> Self {
        if scale > 0. {
            self.illustration_scale = scale;
        }
        self
    }
}

impl ParentElement for EmptyState {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

const ENTER: f32 = 220.;
const STAGGER: f32 = 40.;
const RISE: f32 = 6.;

fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(5)
}

fn lift(entrance: EmptyStateEntrance, delta: f32) -> f32 {
    match entrance {
        EmptyStateEntrance::Rise => (1. - delta) * RISE,
        EmptyStateEntrance::Fade => 0.,
    }
}

fn enter(
    part: Div,
    root: &ElementId,
    index: usize,
    entrance: Option<EmptyStateEntrance>,
) -> AnyElement {
    let Some(entrance) = entrance else {
        return part.into_any_element();
    };
    let delay = STAGGER * index as f32;
    let total = ENTER + delay;
    part.relative()
        .with_animation(
            ElementId::Name(format!("{root}-enter-{index}").into()),
            gpui::Animation::new(Duration::from_millis(total as u64))
                .with_easing(move |t| ease_out(((t * total - delay) / ENTER).clamp(0., 1.))),
            move |part, delta| part.opacity(delta).top(px(lift(entrance, delta))),
        )
        .into_any_element()
}

fn action(button: EmptyStateAction, colors: &EmptyStateColors) -> AnyElement {
    let primary = button.variant == ActionVariant::Primary;
    let (bg, fg, border, hover) = if primary {
        (
            colors.foreground,
            colors.background,
            colors.foreground,
            colors::mix(colors.foreground, colors.background, 0.85),
        )
    } else {
        (
            colors.surface,
            colors.foreground,
            colors.border,
            colors::mix(colors.foreground, colors.surface, 0.04),
        )
    };
    let disabled = button.disabled;
    div()
        .id(button.id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .min_h(px(36.))
        .px(px(16.))
        .py(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(14.))
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when(disabled, |this| this.opacity(0.5))
        .when(!disabled, |this| {
            this.cursor_pointer().hover(move |style| {
                style
                    .bg(hover)
                    .border_color(if primary { hover } else { border })
            })
        })
        .when_some(button.icon, |this, icon| {
            this.child(div().flex().flex_none().child(icon))
        })
        .child(button.label)
        .when_some(button.on_click.filter(|_| !disabled), |this, handler| {
            this.on_click(move |event, window, cx| handler(event, window, cx))
        })
        .into_any_element()
}

fn link(link: EmptyStateLink, root: &ElementId, colors: &EmptyStateColors) -> AnyElement {
    let foreground = colors.foreground;
    div()
        .id(ElementId::Name(format!("{root}-link").into()))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(colors.muted)
        .cursor_pointer()
        .hover(move |style| style.text_color(foreground))
        .child(img(image::info(colors.muted)).size(px(14.)).flex_none())
        .child(link.label)
        .when_some(link.on_click, |this, handler| {
            this.on_click(move |event, window, cx| handler(event, window, cx))
        })
        .into_any_element()
}

fn guide(guide: EmptyStateGuide, colors: &EmptyStateColors) -> AnyElement {
    let hover = colors::mix(colors.foreground, colors.surface, 0.04);
    div()
        .id(guide.id)
        .flex()
        .items_center()
        .gap(px(10.))
        .min_w_0()
        .px(px(14.))
        .py(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(colors.border)
        .text_color(colors.foreground)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .when_some(guide.icon, |this, icon| {
            this.child(
                div()
                    .flex()
                    .flex_none()
                    .text_color(colors.muted)
                    .child(icon),
            )
        })
        .child(div().min_w_0().truncate().child(guide.label))
        .child(
            img(image::chevron(colors.muted))
                .size(px(16.))
                .ml_auto()
                .flex_none(),
        )
        .when_some(guide.on_click, |this, handler| {
            this.on_click(move |event, window, cx| handler(event, window, cx))
        })
        .into_any_element()
}

fn art(
    illustration: Illustration,
    looping: Option<IllustrationLoop>,
    colors: &EmptyStateColors,
    root: &ElementId,
    pace: motion::Pace,
    cx: &App,
) -> AnyElement {
    let (w, h) = illustration.size();
    match looping.filter(|_| !cx.reduce_motion()) {
        Some(kind) => motion::looped(illustration, kind, colors, root, pace).into_any_element(),
        None => img(image::illustration(illustration, colors))
            .w(px(w * pace.scale))
            .h(px(h * pace.scale))
            .flex_none()
            .into_any_element(),
    }
}

/// An illustration on its own, without the text and the actions of an [`EmptyState`].
///
/// ```ignore
/// use gpui_empty_states::{Artwork, Illustration, IllustrationLoop};
///
/// Artwork::new("inbox-art", Illustration::Inbox)
///     .scale(0.5)
///     .looping(IllustrationLoop::Float)
/// ```
#[derive(IntoElement)]
pub struct Artwork {
    id: ElementId,
    illustration: Illustration,
    colors: Option<EmptyStateColors>,
    looping: Option<IllustrationLoop>,
    loop_speed: f32,
    scale: f32,
}

impl Artwork {
    /// An illustration at its own size. The id scopes its loop animation.
    pub fn new(id: impl Into<ElementId>, illustration: Illustration) -> Self {
        Self {
            id: id.into(),
            illustration,
            colors: None,
            looping: None,
            loop_speed: 1.,
            scale: 1.,
        }
    }

    /// Overrides the palette. Without it, the light or dark palette follows the window appearance.
    pub fn colors(mut self, colors: EmptyStateColors) -> Self {
        self.colors = Some(colors);
        self
    }

    /// Keeps the illustration moving in a loop. Stays still when the system asks for reduced motion.
    pub fn looping(mut self, looping: IllustrationLoop) -> Self {
        self.looping = Some(looping);
        self
    }

    /// Plays the loop faster or slower. Values of zero and below are ignored.
    pub fn loop_speed(mut self, speed: f32) -> Self {
        if speed > 0. {
            self.loop_speed = speed;
        }
        self
    }

    /// Draws the illustration larger or smaller than its own size. Values of zero and below are
    /// ignored.
    pub fn scale(mut self, scale: f32) -> Self {
        if scale > 0. {
            self.scale = scale;
        }
        self
    }
}

impl RenderOnce for Artwork {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = self
            .colors
            .unwrap_or_else(|| EmptyStateColors::for_appearance(window.appearance()));
        let pace = motion::Pace {
            scale: self.scale,
            speed: self.loop_speed,
        };
        art(self.illustration, self.looping, &colors, &self.id, pace, cx)
    }
}

impl RenderOnce for EmptyState {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = self
            .colors
            .unwrap_or_else(|| EmptyStateColors::for_appearance(window.appearance()));
        let large = self.size == EmptyStateSize::Lg;
        let root = self.id;
        let entrance = self.entrance;
        let mut index = 0;
        let mut next = || {
            index += 1;
            index - 1
        };

        let mut main = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .gap(px(if large { 24. } else { 20. }));

        if let Some(illustration) = self.illustration {
            let pace = motion::Pace {
                scale: self.illustration_scale,
                speed: self.loop_speed,
            };
            let art = art(illustration, self.looping, &colors, &root, pace, cx);
            main = main.child(enter(
                div().flex().justify_center().child(art),
                &root,
                next(),
                entrance,
            ));
        }

        main = main.child(enter(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(if large { 24. } else { 16. }))
                        .line_height(relative(if large { 1.25 } else { 1.4 }))
                        .text_color(colors.foreground)
                        .child(self.title),
                )
                .when_some(self.description, |this, description| {
                    this.child(
                        div()
                            .max_w(px(if large { 400. } else { 384. }))
                            .text_size(px(14.))
                            .line_height(relative(1.625))
                            .text_color(colors.muted)
                            .child(description),
                    )
                }),
            &root,
            next(),
            entrance,
        ));

        if !self.actions.is_empty() || !self.children.is_empty() {
            main = main.child(enter(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.))
                    .children(
                        self.actions
                            .into_iter()
                            .map(|button| action(button, &colors)),
                    )
                    .children(self.children),
                &root,
                next(),
                entrance,
            ));
        }

        if let Some(help) = self.link {
            main = main.child(enter(
                div()
                    .flex()
                    .justify_center()
                    .child(link(help, &root, &colors)),
                &root,
                next(),
                entrance,
            ));
        }

        let guides = (!self.guides.is_empty()).then(|| {
            enter(
                div()
                    .w_full()
                    .max_w(px(448.))
                    .text_size(px(if large { 14. } else { 12. }))
                    .when_some(self.guides_title, |this, title| {
                        this.child(div().mb(px(12.)).text_color(colors.muted).child(title))
                    })
                    .child(
                        div()
                            .grid()
                            .grid_cols(2)
                            .gap(px(12.))
                            .children(self.guides.into_iter().map(|card| guide(card, &colors))),
                    ),
                &root,
                next(),
                entrance,
            )
        });

        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .w_full()
            .min_w_0()
            .text_center()
            .text_color(colors.foreground)
            .gap(px(if large { 96. } else { 40. }))
            .when(large, |this| this.px(px(20.)).py(px(48.)))
            .when(!large, |this| this.min_h(px(300.)).px(px(24.)).py(px(48.)))
            .child(main)
            .children(guides)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_rise_entrance_lifts() {
        assert_eq!(lift(EmptyStateEntrance::Rise, 0.), RISE);
        assert_eq!(lift(EmptyStateEntrance::Rise, 1.), 0.);
        assert_eq!(lift(EmptyStateEntrance::Fade, 0.), 0.);
    }

    #[test]
    fn speed_and_scale_ignore_zero_and_below() {
        let state = EmptyState::new("state", "Title")
            .loop_speed(0.)
            .illustration_scale(-1.);
        assert_eq!(state.loop_speed, 1.);
        assert_eq!(state.illustration_scale, 1.);
        let state = state.loop_speed(2.).illustration_scale(1.5);
        assert_eq!(state.loop_speed, 2.);
        assert_eq!(state.illustration_scale, 1.5);
    }

    #[test]
    fn artwork_ignores_a_scale_of_zero_and_below() {
        let art = Artwork::new("art", Illustration::Inbox)
            .scale(0.)
            .loop_speed(-2.);
        assert_eq!((art.scale, art.loop_speed), (1., 1.));
        assert_eq!(art.scale(0.5).scale, 0.5);
    }

    #[test]
    fn animated_is_the_rise_entrance() {
        let state = EmptyState::new("state", "Title").animated(true);
        assert_eq!(state.entrance, Some(EmptyStateEntrance::Rise));
        assert_eq!(state.animated(false).entrance, None);
    }
}

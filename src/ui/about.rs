use chrono::NaiveDate;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::about::{Coverage, FEATURES, Feature, Release, features, releases};
use crate::palette::px;
use crate::palette::*;
use crate::settings::MAIN_KEY;
use crate::ui::page::{heading, page, scroll_with_arrows};
use crate::ui::parts::{icon_button, pressable};

pub struct AboutClosed;

pub struct About {
    releases: Vec<Release>,
    shown: Option<Coverage>,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<AboutClosed> for About {}

impl About {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            releases: releases(),
            shown: None,
            scroll: ScrollHandle::new(),
            focus,
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if scroll_with_arrows(&self.scroll, event) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn chip(&self, coverage: Option<Coverage>, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.shown == coverage;
        let (label, count) = match coverage {
            Some(coverage) => (coverage.label(), features(coverage).count()),
            None => ("All", FEATURES.len()),
        };
        let (fill, ink, quiet) = if on {
            (ACCENT, ON_ACCENT, CHIP_COUNT_ON_ACCENT)
        } else {
            (BAND, SECONDARY, tertiary())
        };
        pressable(div().id(label), Role::Button, format!("{label}, {count}"))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .h(px(28.))
            .px(px(11.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(themed_rgb(fill))
            .text_color(themed_rgb(ink))
            .text_size(text_px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .when(on, |el| {
                el.hover(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                    .focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
            })
            .when(!on, |el| el.hover(|style| style.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG))))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.shown = coverage;
                cx.notify();
            }))
            .child(label)
            .child(div().text_color(themed_rgb(quiet)).child(count.to_string()))
    }
}

fn release_date(date: &str) -> String {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|date| date.format("%-d %B %Y").to_string())
        .unwrap_or_else(|_| date.to_string())
}

fn release_notes(release: &Release) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(release.version))
                .child(
                    div()
                        .text_size(text_px(12.5))
                        .text_color(themed_rgb(tertiary()))
                        .child(release_date(release.date)),
                ),
        )
        .children(release.changes.iter().map(|change| {
            div()
                .flex()
                .gap(px(10.))
                .child(div().flex_none().mt(text_px(8.)).size(px(4.)).rounded_full().bg(themed_rgb(WAVE)))
                .child(div().flex_1().min_w(px(0.)).text_color(themed_rgb(SECONDARY)).child(change.replace("Ctrl", MAIN_KEY)))
        }))
}

fn feature_row(feature: &Feature) -> impl IntoElement {
    div()
        .py(px(7.))
        .child(div().font_weight(FontWeight::MEDIUM).child(feature.name))
        .when(!feature.note.is_empty(), |el| {
            el.child(
                div()
                    .text_size(text_px(12.5))
                    .text_color(themed_rgb(tertiary()))
                    .child(feature.note.replace("Ctrl", MAIN_KEY)),
            )
        })
}

impl Render for About {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = window.viewport_size().width >= px(1120.);
        let groups = Coverage::ALL
            .into_iter()
            .filter(|coverage| self.shown.is_none_or(|shown| shown == *coverage))
            .map(|coverage| {
                div()
                    .child(
                        div()
                            .id(coverage.label())
                            .role(Role::Heading)
                            .aria_level(3)
                            .aria_label(coverage.label())
                            .pt(px(18.))
                            .pb(px(4.))
                            .text_size(text_px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(themed_rgb(tertiary()))
                            .child(coverage.label().to_uppercase()),
                    )
                    .children(features(coverage).map(feature_row))
            });
        let changes = div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .when(wide, |el| el.w(px(320.)).flex_none())
            .child(heading("latest-changes", 2, "Latest changes"))
            .children(self.releases.iter().map(release_notes));
        let comparison = div()
            .when(wide, |el| el.flex_1().min_w(px(0.)))
            .child(heading("compared", 2, "Compared with WhatsApp"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .pt(px(12.))
                    .child(self.chip(None, cx))
                    .children(Coverage::ALL.into_iter().map(|coverage| self.chip(Some(coverage), cx).into_any_element()).collect::<Vec<_>>()),
            )
            .children(groups);
        page(
            "Changes and features",
            None,
            icon_button("about-close", "close", 18., false)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(AboutClosed))),
            &self.scroll,
            div()
                .flex()
                .when(wide, |el| el.gap(px(48.)))
                .when(!wide, |el| el.flex_col().gap(px(32.)))
                .child(changes)
                .child(comparison),
        )
        .track_focus(&self.focus)
        .on_key_down(cx.listener(Self::on_key))
    }
}

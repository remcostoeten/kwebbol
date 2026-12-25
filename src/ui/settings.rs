use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::px;
use crate::palette::*;
use crate::settings::{SHORTCUTS, Settings, settings_path, zoom_step};
use crate::searches;
use crate::store::Store;
use crate::ui::devices::DevicesPanel;
use crate::ui::page::{heading, page, scroll_with_arrows};
use crate::ui::parts::{icon_button, pressable, text_button};
use crate::ui::profile::ProfilePanel;

pub enum SettingsEvent {
    Closed,
    Changed,
    About,
}

pub struct SettingsPage {
    store: Entity<Store>,
    devices: Entity<DevicesPanel>,
    profile: Entity<ProfilePanel>,
    confirm_unlink: bool,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

impl SettingsPage {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&store, |_, _, cx| cx.notify());
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let devices = cx.new(|cx| DevicesPanel::new(store.clone(), cx));
        let profile = cx.new(|cx| ProfilePanel::new(store.clone(), window, cx));
        Self {
            store,
            devices,
            profile,
            confirm_unlink: false,
            scroll: ScrollHandle::new(),
            focus,
            _subscription: subscription,
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if scroll_with_arrows(&self.scroll, event) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn toggle_setting(&mut self, change: fn(&mut Settings), window: &mut Window, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| {
                store.update_settings(change, cx);
                if !store.settings().recent_searches {
                    store.change_searches(searches::clear_recent, cx);
                }
            });
        apply_theme(self.store.read(cx).settings().theme, cx);
        cx.emit(SettingsEvent::Changed);
        window.refresh();
    }

    fn theme_row(&self, current: ColorTheme, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = |label: &'static str, theme: ColorTheme, change: fn(&mut Settings), cx: &mut Context<Self>| {
            let on = current == theme;
            pressable(div().id(label), Role::RadioButton, format!("{label} theme"))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .h(px(30.))
                .px(px(14.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(on, |el| {
                    el.bg(themed_rgb(ACCENT))
                        .text_color(themed_rgb(ON_ACCENT))
                        .hover(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                        .focus_visible(|style| style.bg(themed_rgb(ACCENT_ACTIVE)))
                })
                .when(!on, |el| {
                    el.text_color(themed_rgb(SECONDARY))
                        .hover(|style| style.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG)))
                })
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_setting(change, window, cx)))
                .child(label)
        };
        let sand = choice("Sand", ColorTheme::Sand, |s| s.theme = ColorTheme::Sand, cx);
        let midnight = choice("Midnight", ColorTheme::Midnight, |s| s.theme = ColorTheme::Midnight, cx);
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .px(px(12.))
            .py(px(10.))
            .child(
                div()
                    .flex_1()
                    .child(div().font_weight(FontWeight::MEDIUM).child("Theme"))
                    .child(
                        div()
                            .text_size(text_px(12.5))
                            .text_color(themed_rgb(tertiary()))
                            .child("Sand is light and warm. Midnight is dark."),
                    ),
            )
            .child(
                div()
                    .id("theme")
                    .role(Role::RadioGroup)
                    .aria_label("Theme")
                    .flex()
                    .gap(px(4.))
                    .p(px(4.))
                    .rounded(px(10.))
                    .bg(themed_rgb(FIELD))
                    .child(sand)
                    .child(midnight),
            )
    }

    fn zoom_row(&self, zoom: u32, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .child(
                div()
                    .flex_1()
                    .child(div().font_weight(FontWeight::MEDIUM).child("Zoom"))
                    .child(
                        div()
                            .text_size(text_px(12.5))
                            .text_color(themed_rgb(tertiary()))
                            .child("Make everything in the window larger or smaller."),
                    ),
            )
            .child(
                text_button("zoom-out", "−", false)
                    .aria_label("Zoom out")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_setting(|s| s.zoom = zoom_step(s.zoom, false), window, cx)
                    })),
            )
            .child(
                div()
                    .w(px(48.))
                    .flex()
                    .justify_center()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{zoom}%")),
            )
            .child(
                text_button("zoom-in", "+", false)
                    .aria_label("Zoom in")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_setting(|s| s.zoom = zoom_step(s.zoom, true), window, cx)
                    })),
            )
    }

    fn setting_row(
        &self,
        index: usize,
        title: &'static str,
        body: impl Into<SharedString>,
        on: bool,
        change: fn(&mut Settings),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let body = body.into();
        let toggled = if on { Toggled::True } else { Toggled::False };
        div()
            .id(("setting", index))
            .role(Role::Switch)
            .aria_label(title)
            .aria_description(body.clone())
            .aria_toggled(toggled)
            .focusable()
            .tab_index(0)
            .focus_visible(|style| style.bg(themed_rgb(FOCUS)))
            .flex()
            .items_center()
            .gap(px(16.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(9.))
            .cursor_pointer()
            .hover(|style| style.bg(themed_rgb(HOVER)))
            .on_click(
                cx.listener(move |this, _, window, cx| this.toggle_setting(change, window, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                    .child(
                        div()
                            .text_size(text_px(12.5))
                            .text_color(themed_rgb(tertiary()))
                            .child(body),
                    ),
            )
            .child(
                div()
                    .w(px(36.))
                    .h(px(20.))
                    .rounded(px(10.))
                    .p(px(2.))
                    .flex()
                    .when(on, |el| el.justify_end())
                    .bg(themed_rgb(if on { ACCENT } else { FILE_ICON }))
                    .child(
                        div()
                            .size(px(16.))
                            .rounded_full()
                            .bg(themed_rgb(if on { ON_ACCENT } else { tertiary() })),
                    ),
            )
    }

    fn setting_rows(
        &self,
        first: usize,
        rows: &[(&'static str, &'static str, bool, fn(&mut Settings))],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        rows.iter()
            .enumerate()
            .map(|(ix, (title, body, on, change))| {
                self.setting_row(first + ix, title, *body, *on, *change, cx).into_any_element()
            })
            .collect()
    }

    fn render_shortcuts(&self, settings: &Settings) -> impl IntoElement {
        let path = settings_path().to_string_lossy().to_string();
        div()
            .child(section("shortcuts", "Shortcuts"))
            .children(SHORTCUTS.iter().map(|shortcut| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .py(px(6.))
                    .child(div().text_color(themed_rgb(SECONDARY)).child(shortcut.label))
                    .child(
                        div()
                            .px(px(8.))
                            .h(px(22.))
                            .rounded(px(5.))
                            .bg(themed_rgb(KBD))
                            .flex()
                            .items_center()
                            .text_size(text_px(12.))
                            .child(keystroke_label(&settings.shortcut(shortcut.name))),
                    )
            }))
            .child(
                div()
                    .mt(px(12.))
                    .px(px(12.))
                    .text_size(text_px(12.5))
                    .text_color(themed_rgb(tertiary()))
                    .child(format!(
                        "Shortcuts are changed in {path} under \"shortcuts\", for example \"quit\": \"ctrl-q\". They apply after a restart."
                    )),
            )
    }

    fn render_searches(&self, on: bool, index: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let kept = !searches::recent(self.store.read(cx).searches(), 1).is_empty();
        div()
            .child(section("searches", "Searches"))
            .child(self.setting_row(
                index,
                "Recent searches",
                "Show your last searches before you type in the palette. Off removes them.",
                on,
                |settings| settings.recent_searches = !settings.recent_searches,
                cx,
            ))
            .when(on && kept, |el| {
                el.child(
                    div().px(px(12.)).py(px(6.)).flex().child(
                        text_button("clear-searches", "Clear recent searches", false).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.store
                                    .update(cx, |store, cx| store.change_searches(searches::clear_recent, cx));
                                window.focus(&this.focus, cx);
                            },
                        )),
                    ),
                )
            })
    }

    fn render_unlink(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let confirm_unlink = self.confirm_unlink;
        div()
            .child(section("account", "Account"))
            .child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(div().font_weight(FontWeight::MEDIUM).child("Unlink this computer"))
                            .child(div().text_size(text_px(12.5)).text_color(themed_rgb(tertiary())).child(
                                "Removes Kwebbol from your linked devices and deletes its local messages.",
                            )),
                    )
                    .child(
                        pressable(
                            div().id("unlink"),
                            Role::Button,
                            if confirm_unlink { "Click again to unlink this computer" } else { "Unlink this computer" },
                        )
                            .flex_none()
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .bg(themed_rgb(if confirm_unlink { ACCENT } else { FILE_ICON }))
                            .text_color(themed_rgb(if confirm_unlink { ON_ACCENT } else { PRIMARY }))
                            .focus_visible(|s| s.bg(themed_rgb(FOCUS)).text_color(themed_rgb(STRONG)))
                            .hover(|s| s.bg(themed_rgb(MENU_HOVER)).text_color(themed_rgb(STRONG)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.confirm_unlink {
                                    this.confirm_unlink = false;
                                    this.store.update(cx, |store, _| store.logout());
                                    cx.emit(SettingsEvent::Closed);
                                } else {
                                    this.confirm_unlink = true;
                                }
                                cx.notify();
                            }))
                            .child(if confirm_unlink { "Click again to unlink" } else { "Unlink" }),
                    ),
            )
    }
}

fn section(id: &'static str, label: &'static str) -> Stateful<Div> {
    heading(id, 2, label).px(px(12.)).pb(px(6.))
}

const ENTER_SENDS: &str = if cfg!(target_os = "macos") {
    "Off: Enter adds a line and Cmd Enter sends."
} else {
    "Off: Enter adds a line and Ctrl Enter sends."
};

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = window.viewport_size().width >= px(1120.);
        let settings = self.store.read(cx).settings().clone();
        let linked = self.store.read(cx).linked();
        let appearance: [(&str, &str, bool, fn(&mut Settings)); 2] = [
            ("Larger text", "Increase interface text by 20%.", settings.large_text, |s| s.large_text = !s.large_text),
            ("High contrast", "Use brighter secondary text throughout the app.", settings.high_contrast, |s| s.high_contrast = !s.high_contrast),
        ];
        let now = chrono::Local::now().timestamp();
        let notifications_on = settings.notifications_enabled(now);
        let notifications_body: SharedString = match settings.snooze_until(now) {
            Some(until) => format!("Muted ({}). Turn on to resume now.", crate::mute::until_label(until, now)).into(),
            None => "Show a desktop notification for new messages.".into(),
        };
        let general: [(&str, &str, bool, fn(&mut Settings)); 7] = [
            ("Message previews", "Show the message text in notifications.", settings.notification_previews, |s| s.notification_previews = !s.notification_previews),
            ("Close to tray", "Closing the window keeps Kwebbol running in the tray.", settings.close_to_tray, |s| s.close_to_tray = !s.close_to_tray),
            ("Start minimized at login", "Start Kwebbol in the tray when you log in. Opening it yourself shows the window.", settings.start_minimized, |s| s.start_minimized = !s.start_minimized),
            ("Download photos automatically", "Fetch photos and stickers in the open chat.", settings.auto_download_photos, |s| s.auto_download_photos = !s.auto_download_photos),
            ("Enter sends", ENTER_SENDS, settings.enter_sends, |s| s.enter_sends = !s.enter_sends),
            ("Convert smileys", "Turn smileys such as :-) into emoji.", settings.convert_smileys, |s| s.convert_smileys = !s.convert_smileys),
            ("Link previews", "Add a preview to the first link you send. The page of the link is loaded from this computer.", settings.link_previews, |s| s.link_previews = !s.link_previews),
        ];
        let plus: [(&str, &str, bool, fn(&mut Settings)); 5] = [
            ("Hide blue ticks", "People do not see when you read their messages or play their voice notes. Your phone still shows the chat as read.", settings.hide_read_receipts, |s| s.hide_read_receipts = !s.hide_read_receipts),
            ("Hide online and last seen", "Kwebbol never shows you as online, so your last seen stays at the time you were last online on your phone.", settings.hide_online, |s| s.hide_online = !s.hide_online),
            ("Hide typing", "People do not see that you are typing.", settings.hide_typing, |s| s.hide_typing = !s.hide_typing),
            ("Keep deleted messages", "When someone deletes a message for everyone, you can still show it here. Messages deleted before this was on are gone.", settings.keep_deleted, |s| s.keep_deleted = !s.keep_deleted),
            ("Keep disappearing messages", "Messages stay on this computer when their timer ends. Your phone still removes them, and the sender is not told.", settings.keep_disappearing, |s| s.keep_disappearing = !s.keep_disappearing),
        ];
        let plus_first = appearance.len() + 1 + general.len();
        let choices = div()
            .flex()
            .flex_col()
            .gap(px(26.))
            .when(wide, |el| el.flex_1().min_w(px(0.)))
            .when(linked, |el| el.child(self.profile.clone()))
            .child(
                div()
                    .child(section("appearance", "Appearance"))
                    .child(self.theme_row(settings.theme, cx))
                    .child(self.zoom_row(settings.zoom, cx))
                    .children(self.setting_rows(0, &appearance, cx)),
            )
            .child(
                div()
                    .child(section("general", "General"))
                    .child(self.setting_row(
                        appearance.len(),
                        "Notifications",
                        notifications_body,
                        notifications_on,
                        |s| s.toggle_notifications(chrono::Local::now().timestamp()),
                        cx,
                    ))
                    .children(self.setting_rows(appearance.len() + 1, &general, cx)),
            )
            .child(
                div()
                    .child(section("plus", "Plus"))
                    .children(self.setting_rows(plus_first, &plus, cx)),
            )
            .child(self.render_searches(settings.recent_searches, plus_first + plus.len(), cx))
            .child(self.devices.clone())
            .when(linked, |el| el.child(self.render_unlink(cx)));
        let shortcuts = div()
            .when(wide, |el| el.w(px(330.)).flex_none())
            .child(self.render_shortcuts(&settings));
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                text_button("settings-about", "Changes and features", false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::About))),
            )
            .child(
                icon_button("settings-close", "close", 18., false)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Closed))),
            );
        page(
            "Settings",
            Some(format!("Kwebbol {}", env!("CARGO_PKG_VERSION")).into()),
            actions,
            &self.scroll,
            div()
                .flex()
                .when(wide, |el| el.gap(px(40.)))
                .when(!wide, |el| el.flex_col().gap(px(26.)))
                .child(choices)
                .child(shortcuts),
        )
        .track_focus(&self.focus)
        .on_key_down(cx.listener(Self::on_key))
    }
}

/**
 * @name keystroke_label
 * @description A shortcut the way it is printed on the keys.
 *
 * @example
 * assert_eq!(keystroke_label("ctrl-k"), "Ctrl K");
 */
pub fn keystroke_label(keys: &str) -> String {
    let (held, minus) = match keys.strip_suffix("--") {
        Some(held) => (held, true),
        None => (keys, false),
    };
    held.split('-')
        .chain(minus.then_some("minus"))
        .map(|part| match part {
            "minus" => "−".to_string(),
            "=" => "+".to_string(),
            "ctrl" => "Ctrl".to_string(),
            "shift" => "Shift".to_string(),
            "alt" => "Alt".to_string(),
            "cmd" if cfg!(target_os = "macos") => "Cmd".to_string(),
            "super" | "cmd" => "Super".to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            other => other.to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

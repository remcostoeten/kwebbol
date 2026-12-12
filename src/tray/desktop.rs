use std::sync::Arc;

use async_channel::Sender;
use gpui_kit::{App, SystemNotification};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{BadIcon, Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{Action, Announcement, Snapshot, pixmap, unread_label};

const ICON_PIXELS: u32 = if cfg!(target_os = "macos") { 36 } else { 32 };
const ICON_SCALE: f64 = if cfg!(target_os = "macos") { 2. } else { 1. };
const MENU_ON_LEFT_CLICK: bool = cfg!(target_os = "macos");
const OPEN: &str = "open";
const NOTIFICATIONS: &str = "notifications";
const QUIT: &str = "quit";
const CALL_TAG: &str = "call:";

pub struct Tray {
    item: TrayIcon,
    notifications: CheckMenuItem,
}

impl Tray {
    pub fn update(&self, snapshot: Snapshot) {
        let shown = icon(&snapshot)
            .map_err(|error| error.to_string())
            .and_then(|icon| self.item.set_icon(Some(icon)).map_err(|error| error.to_string()))
            .and_then(|()| self.item.set_tooltip(Some(tooltip(&snapshot))).map_err(|error| error.to_string()));
        if let Err(error) = shown {
            eprintln!("could not update the tray icon: {error}");
        }
        self.notifications.set_checked(snapshot.notifications);
    }
}

fn icon(snapshot: &Snapshot) -> Result<Icon, BadIcon> {
    let pixels = pixmap(ICON_PIXELS, snapshot.unread > 0);
    Icon::from_rgba_with_scale(pixels, ICON_PIXELS, ICON_PIXELS, ICON_SCALE)
}

fn tooltip(snapshot: &Snapshot) -> String {
    format!("Kwebbol\n{}", unread_label(snapshot.unread))
}

fn build(snapshot: &Snapshot) -> Result<Tray, String> {
    let notifications = CheckMenuItem::with_id(NOTIFICATIONS, "Notifications", true, snapshot.notifications, None);
    let menu = Menu::with_items(&[
        &MenuItem::with_id(OPEN, "Open Kwebbol", true, None),
        &PredefinedMenuItem::separator(),
        &notifications,
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(QUIT, "Quit Kwebbol", true, None),
    ])
    .map_err(|error| error.to_string())?;
    let item = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(MENU_ON_LEFT_CLICK)
        .with_tooltip(tooltip(snapshot))
        .with_icon(icon(snapshot).map_err(|error| error.to_string())?)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(Tray { item, notifications })
}

/**
 * @name start
 * @description Shows the tray icon; its menu actions arrive on the given channel. Must run on the main thread. Returns None when the system refuses the icon.
 *
 * @example
 * let tray = start(Snapshot::default(), sender);
 */
pub fn start(snapshot: Snapshot, send: Sender<Action>) -> Option<Tray> {
    let clicks = send.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let action = match event.id.as_ref() {
            OPEN => Action::Show,
            NOTIFICATIONS => Action::ToggleNotifications,
            QUIT => Action::Quit,
            _ => return,
        };
        send.try_send(action).ok();
    })));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        let left_released = matches!(
            event,
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
        );
        if left_released && !MENU_ON_LEFT_CLICK {
            clicks.try_send(Action::Show).ok();
        }
    }));
    match build(&snapshot) {
        Ok(tray) => Some(tray),
        Err(error) => {
            eprintln!("no tray icon: {error}");
            None
        }
    }
}

/**
 * @name announce
 * @description Shows a notification of the system. A newer message in the same chat replaces it, and clicking it reports the chat back to the app.
 *
 * @example
 * announce(Announcement { title, body, chat, ringing: false }, sender, cx);
 */
pub fn announce(announcement: Announcement, send: Sender<Action>, cx: &App) {
    cx.on_system_notification_response(move |response, _| {
        let chat = response.tag.strip_prefix(CALL_TAG).unwrap_or(&response.tag);
        send.try_send(Action::OpenChat(chat.to_string())).ok();
    });
    let kind = if announcement.ringing { CALL_TAG } else { "" };
    cx.show_system_notification(SystemNotification {
        tag: format!("{kind}{}", announcement.chat).into(),
        title: announcement.title.into(),
        body: announcement.body.into(),
        actions: Vec::new(),
    });
}

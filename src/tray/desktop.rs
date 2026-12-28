use std::sync::Arc;

use async_channel::Sender;
use gpui_kit::{App, SystemNotification, SystemNotificationAction};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{BadIcon, Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{
    Action, Announcement, CallState, MAX_UNREAD_ITEMS, NotificationSnooze, Snapshot, cached_pixmap,
    chat_menu_label,
};

const ICON_PIXELS: u32 = if cfg!(target_os = "macos") { 36 } else { 32 };
const ICON_SCALE: f64 = if cfg!(target_os = "macos") { 2. } else { 1. };
const MENU_ON_LEFT_CLICK: bool = cfg!(target_os = "macos");

const SHOW: &str = "show";
const HIDE: &str = "hide";
const NEW_CHAT: &str = "new-chat";
const ANSWER_CALL: &str = "answer-call";
const END_CALL: &str = "end-call";
const TOGGLE_CALL_MUTE: &str = "toggle-call-mute";
const NOTIFICATIONS_ON: &str = "notifications-on";
const SNOOZE_15M: &str = "snooze-15m";
const SNOOZE_1H: &str = "snooze-1h";
const SNOOZE_TOMORROW: &str = "snooze-tomorrow";
const NOTIFICATIONS_OFF: &str = "notifications-off";
const NOTIFICATION_PREVIEWS: &str = "notification-previews";
const QUIT: &str = "quit";
const CHAT_PREFIX: &str = "chat:";
const CALL_TAG: &str = "call:";

pub struct Tray {
    item: TrayIcon,
}

impl Tray {
    pub fn update(&self, snapshot: Snapshot) {
        let now = chrono::Local::now().timestamp();
        let shown = icon(&snapshot)
            .map_err(|error| error.to_string())
            .and_then(|icon| self.item.set_icon(Some(icon)).map_err(|error| error.to_string()))
            .and_then(|()| {
                self.item
                    .set_tooltip(Some(tooltip(&snapshot, now)))
                    .map_err(|error| error.to_string())
            })
            .and_then(|()| {
                let menu = build_menu(&snapshot, now)?;
                self.item.set_menu(Some(Box::new(menu)));
                Ok(())
            });
        if let Err(error) = shown {
            log::error!("could not update the tray icon: {error}");
        }
    }
}

fn icon(snapshot: &Snapshot) -> Result<Icon, BadIcon> {
    let pixels = cached_pixmap(ICON_PIXELS, snapshot.icon_state()).to_vec();
    Icon::from_rgba_with_scale(pixels, ICON_PIXELS, ICON_PIXELS, ICON_SCALE)
}

fn tooltip(snapshot: &Snapshot, now: i64) -> String {
    format!("Kwebbol\n{}", snapshot.tooltip_description(now))
}

fn snooze_id(choice: NotificationSnooze) -> &'static str {
    match choice {
        NotificationSnooze::Minutes15 => SNOOZE_15M,
        NotificationSnooze::Hour1 => SNOOZE_1H,
        NotificationSnooze::UntilTomorrow => SNOOZE_TOMORROW,
        NotificationSnooze::Off => NOTIFICATIONS_OFF,
    }
}

fn build_menu(snapshot: &Snapshot, now: i64) -> Result<Menu, String> {
    let menu = Menu::new();
    let append = |item: &dyn tray_icon::menu::IsMenuItem| {
        menu.append(item).map_err(|error| error.to_string())
    };

    if let Some(call) = &snapshot.call {
        if let Some(status) = snapshot.call_status_label() {
            append(&MenuItem::new(status, false, None))?;
        }
        match call {
            CallState::Ringing { .. } => {
                append(&MenuItem::with_id(ANSWER_CALL, "Answer", true, None))?;
                append(&MenuItem::with_id(END_CALL, "Decline", true, None))?;
            }
            CallState::Active { muted, .. } => {
                let mute_label = if *muted {
                    "Unmute microphone"
                } else {
                    "Mute microphone"
                };
                append(&MenuItem::with_id(TOGGLE_CALL_MUTE, mute_label, true, None))?;
                append(&MenuItem::with_id(END_CALL, "Hang up", true, None))?;
            }
        }
        append(&PredefinedMenuItem::separator())?;
    }

    if let Some(status) = snapshot.connection.status_label() {
        append(&MenuItem::new(status, false, None))?;
        append(&PredefinedMenuItem::separator())?;
    }

    if !snapshot.unread_chats.is_empty() {
        for chat in snapshot.unread_chats.iter().take(MAX_UNREAD_ITEMS) {
            let id = format!("{CHAT_PREFIX}{}", chat.id);
            append(&MenuItem::with_id(id, chat_menu_label(chat), true, None))?;
        }
        append(&PredefinedMenuItem::separator())?;
    }

    let window_id = if snapshot.window_active { HIDE } else { SHOW };
    append(&MenuItem::with_id(window_id, snapshot.window_action_label(), true, None))?;
    append(&MenuItem::with_id(NEW_CHAT, "New chat", snapshot.linked, None))?;
    append(&PredefinedMenuItem::separator())?;

    let notifications = Submenu::new(snapshot.notifications_menu_label(now), true);
    if !snapshot.notifications_enabled(now) {
        notifications
            .append(&MenuItem::with_id(NOTIFICATIONS_ON, "Turn on", true, None))
            .map_err(|error| error.to_string())?;
        notifications
            .append(&PredefinedMenuItem::separator())
            .map_err(|error| error.to_string())?;
    }
    for choice in NotificationSnooze::ALL {
        if choice == NotificationSnooze::Off && !snapshot.notifications {
            continue;
        }
        notifications
            .append(&MenuItem::with_id(snooze_id(choice), choice.label(), true, None))
            .map_err(|error| error.to_string())?;
    }
    append(&notifications)?;
    append(&CheckMenuItem::with_id(
        NOTIFICATION_PREVIEWS,
        "Notification previews",
        true,
        snapshot.notification_previews,
        None,
    ))?;
    append(&PredefinedMenuItem::separator())?;
    append(&MenuItem::with_id(QUIT, "Quit Kwebbol", true, None))?;
    Ok(menu)
}

fn build(snapshot: &Snapshot) -> Result<Tray, String> {
    let now = chrono::Local::now().timestamp();
    let menu = build_menu(snapshot, now)?;
    let item = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(MENU_ON_LEFT_CLICK)
        .with_tooltip(tooltip(snapshot, now))
        .with_icon(icon(snapshot).map_err(|error| error.to_string())?)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(Tray { item })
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
        let id = event.id.as_ref();
        let action = if let Some(chat) = id.strip_prefix(CHAT_PREFIX) {
            Action::OpenChat(chat.to_string())
        } else {
            match id {
                SHOW => Action::Show,
                HIDE => Action::Hide,
                NEW_CHAT => Action::NewChat,
                ANSWER_CALL => Action::AnswerCall,
                END_CALL => Action::EndCall,
                TOGGLE_CALL_MUTE => Action::ToggleCallMute,
                NOTIFICATIONS_ON => Action::EnableNotifications,
                SNOOZE_15M => Action::SnoozeNotifications(NotificationSnooze::Minutes15),
                SNOOZE_1H => Action::SnoozeNotifications(NotificationSnooze::Hour1),
                SNOOZE_TOMORROW => Action::SnoozeNotifications(NotificationSnooze::UntilTomorrow),
                NOTIFICATIONS_OFF => Action::SnoozeNotifications(NotificationSnooze::Off),
                NOTIFICATION_PREVIEWS => Action::ToggleNotificationPreviews,
                QUIT => Action::Quit,
                _ => return,
            }
        };
        send.try_send(action).ok();
    })));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } if !MENU_ON_LEFT_CLICK => {
                clicks.try_send(Action::ToggleWindow).ok();
            }
            TrayIconEvent::Click {
                button: MouseButton::Middle,
                button_state: MouseButtonState::Up,
                ..
            } => {
                clicks.try_send(Action::SecondaryActivate).ok();
            }
            _ => {}
        }
    }));
    match build(&snapshot) {
        Ok(tray) => Some(tray),
        Err(error) => {
            log::error!("no tray icon: {error}");
            None
        }
    }
}

/**
 * @name announce
 * @description Shows a notification of the system. A newer message in the same chat replaces it, and clicking it reports the chat or call action back to the app.
 *
 * @example
 * announce(Announcement { title, body, chat, ringing: false, avatar: None }, sender, cx);
 */
pub fn announce(announcement: Announcement, send: Sender<Action>, cx: &App) {
    cx.on_system_notification_response(move |response, _| {
        let action = match response.action_id.as_deref() {
            Some("answer") => Action::AnswerCall,
            Some("decline") => Action::EndCall,
            _ => {
                let chat = response.tag.strip_prefix(CALL_TAG).unwrap_or(&response.tag);
                Action::OpenChat(chat.to_string())
            }
        };
        send.try_send(action).ok();
    });
    let kind = if announcement.ringing { CALL_TAG } else { "" };
    let actions = if announcement.ringing {
        vec![
            SystemNotificationAction {
                id: "answer".into(),
                label: "Answer".into(),
            },
            SystemNotificationAction {
                id: "decline".into(),
                label: "Decline".into(),
            },
        ]
    } else {
        Vec::new()
    };
    cx.show_system_notification(SystemNotification {
        tag: format!("{kind}{}", announcement.chat).into(),
        title: announcement.title.into(),
        body: announcement.body.into(),
        actions,
    });
}

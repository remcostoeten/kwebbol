use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use async_channel::Sender;
use futures_lite::stream::StreamExt;
use gpui_kit::App;
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{Category, Icon, MenuItem, Status, ToolTip};

use super::{
    Action, Announcement, CallState, IconState, MAX_UNREAD_ITEMS, NotificationSnooze, Snapshot,
    cached_pixmap, chat_menu_label, escape_mnemonic,
};

const SIZES: [u32; 4] = [22, 32, 44, 64];
const NOTIFICATION_ICON_PIXELS: u32 = 128;
const NOTIFICATIONS: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";

static ICONS_CACHE: [OnceLock<Vec<Icon>>; IconState::COUNT] =
    [const { OnceLock::new() }; IconState::COUNT];
static APP_NOTIFICATION_ICON: OnceLock<Option<image::RgbaImage>> = OnceLock::new();

struct Item {
    snapshot: Snapshot,
    send: Sender<Action>,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "kwebbol".into()
    }

    fn title(&self) -> String {
        "Kwebbol".into()
    }

    fn category(&self) -> Category {
        Category::Communications
    }

    fn status(&self) -> Status {
        if self.snapshot.needs_attention() {
            Status::NeedsAttention
        } else {
            Status::Active
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        cached_icons(self.snapshot.icon_state())
    }

    fn attention_icon_pixmap(&self) -> Vec<Icon> {
        cached_icons(self.snapshot.icon_state())
    }

    fn tool_tip(&self) -> ToolTip {
        let now = chrono::Local::now().timestamp();
        ToolTip {
            title: "Kwebbol".into(),
            description: self.snapshot.tooltip_description(now),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send.try_send(Action::ToggleWindow).ok();
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send.try_send(Action::SecondaryActivate).ok();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let now = chrono::Local::now().timestamp();
        let mut items: Vec<MenuItem<Self>> = Vec::new();

        if let Some(call) = &self.snapshot.call {
            if let Some(status) = self.snapshot.call_status_label() {
                items.push(
                    StandardItem {
                        label: escape_mnemonic(&status),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            }
            match call {
                CallState::Ringing { .. } => {
                    items.push(
                        StandardItem {
                            label: "Answer".into(),
                            activate: Box::new(|tray: &mut Item| {
                                tray.send.try_send(Action::AnswerCall).ok();
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                    items.push(
                        StandardItem {
                            label: "Decline".into(),
                            activate: Box::new(|tray: &mut Item| {
                                tray.send.try_send(Action::EndCall).ok();
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                }
                CallState::Active { muted, .. } => {
                    let mute_label = if *muted {
                        "Unmute microphone"
                    } else {
                        "Mute microphone"
                    };
                    items.push(
                        StandardItem {
                            label: mute_label.into(),
                            activate: Box::new(|tray: &mut Item| {
                                tray.send.try_send(Action::ToggleCallMute).ok();
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                    items.push(
                        StandardItem {
                            label: "Hang up".into(),
                            activate: Box::new(|tray: &mut Item| {
                                tray.send.try_send(Action::EndCall).ok();
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                }
            }
            items.push(MenuItem::Separator);
        }

        if let Some(status) = self.snapshot.connection.status_label() {
            items.push(
                StandardItem {
                    label: escape_mnemonic(&status),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            items.push(MenuItem::Separator);
        }

        if !self.snapshot.unread_chats.is_empty() {
            for chat in self.snapshot.unread_chats.iter().take(MAX_UNREAD_ITEMS) {
                let id = chat.id.clone();
                items.push(
                    StandardItem {
                        label: escape_mnemonic(&chat_menu_label(chat)),
                        activate: Box::new(move |tray: &mut Item| {
                            tray.send.try_send(Action::OpenChat(id.clone())).ok();
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            items.push(MenuItem::Separator);
        }

        let window_active = self.snapshot.window_active;
        items.push(
            StandardItem {
                label: self.snapshot.window_action_label().into(),
                activate: Box::new(move |tray: &mut Item| {
                    let action = if window_active { Action::Hide } else { Action::Show };
                    tray.send.try_send(action).ok();
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "New chat".into(),
                enabled: self.snapshot.linked,
                activate: Box::new(|tray: &mut Item| {
                    tray.send.try_send(Action::NewChat).ok();
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);

        let mut notification_items: Vec<MenuItem<Self>> = Vec::new();
        if !self.snapshot.notifications_enabled(now) {
            notification_items.push(
                StandardItem {
                    label: "Turn on".into(),
                    activate: Box::new(|tray: &mut Item| {
                        tray.send.try_send(Action::EnableNotifications).ok();
                    }),
                    ..Default::default()
                }
                .into(),
            );
            notification_items.push(MenuItem::Separator);
        }
        for choice in NotificationSnooze::ALL {
            if choice == NotificationSnooze::Off && !self.snapshot.notifications {
                continue;
            }
            notification_items.push(
                StandardItem {
                    label: choice.label().into(),
                    activate: Box::new(move |tray: &mut Item| {
                        tray.send.try_send(Action::SnoozeNotifications(choice)).ok();
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(
            SubMenu {
                label: escape_mnemonic(&self.snapshot.notifications_menu_label(now)),
                submenu: notification_items,
                ..Default::default()
            }
            .into(),
        );
        items.push(
            CheckmarkItem {
                label: "Notification previews".into(),
                checked: self.snapshot.notification_previews,
                activate: Box::new(|tray: &mut Item| {
                    tray.send.try_send(Action::ToggleNotificationPreviews).ok();
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);

        items.push(
            StandardItem {
                label: "Quit Kwebbol".into(),
                activate: Box::new(|tray: &mut Item| {
                    tray.send.try_send(Action::Quit).ok();
                }),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

fn cached_icons(state: IconState) -> Vec<Icon> {
    ICONS_CACHE[state.index()]
        .get_or_init(|| {
            SIZES
                .iter()
                .map(|&size| Icon {
                    width: size as i32,
                    height: size as i32,
                    data: argb(cached_pixmap(size, state).to_vec()),
                })
                .collect()
        })
        .clone()
}

fn argb(mut pixels: Vec<u8>) -> Vec<u8> {
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.rotate_right(1);
    }
    pixels
}

fn app_notification_icon() -> Option<image::RgbaImage> {
    APP_NOTIFICATION_ICON
        .get_or_init(|| {
            let decoded = image::load_from_memory(include_bytes!("../../assets/kwebbol.png")).ok()?;
            Some(decoded.thumbnail(NOTIFICATION_ICON_PIXELS, NOTIFICATION_ICON_PIXELS).into_rgba8())
        })
        .clone()
}

fn avatar_notification_icon(path: Option<&str>) -> Option<image::RgbaImage> {
    let path = path?;
    let key = crate::security::data_key().ok()?;
    let bytes = crate::security::read_media_file(Path::new(path), &key).ok()?;
    Some(crate::images::decode(&bytes, NOTIFICATION_ICON_PIXELS)?.into_rgba8())
}

fn notification_icon(avatar: Option<&str>) -> Option<image::RgbaImage> {
    avatar_notification_icon(avatar).or_else(app_notification_icon)
}

async fn reply_server() -> Option<zbus::Connection> {
    let connection = zbus::Connection::session().await.ok()?;
    let capabilities: Vec<String> = connection
        .call_method(
            Some(NOTIFICATIONS),
            NOTIFICATIONS_PATH,
            Some(NOTIFICATIONS),
            "GetCapabilities",
            &(),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    capabilities
        .iter()
        .any(|capability| capability == "inline-reply")
        .then_some(connection)
}

async fn announce_with_reply(
    connection: &zbus::Connection,
    announcement: &Announcement,
    send: &Sender<Action>,
) -> zbus::Result<()> {
    let bus = zbus::fdo::DBusProxy::new(connection).await?;
    for member in ["ActionInvoked", "NotificationClosed", "NotificationReplied"] {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(NOTIFICATIONS)
            .member(member)
            .build()?;
        bus.add_match_rule(rule).await?;
    }
    let mut signals = zbus::MessageStream::from(connection);
    let mut hints = HashMap::from([("x-kde-reply-placeholder-text", zbus::Variant::from("Reply"))]);
    if let Some(image) = notification_icon(announcement.avatar.as_deref()) {
        let (width, height) = image.dimensions();
        let (width, height) = (width as i32, height as i32);
        let data = (width, height, width * 4, true, 8i32, 4i32, image.into_raw());
        hints.insert("image-data", zbus::Variant::Structure(data.into()));
    }
    let actions = vec!["default", "Open", "mark-read", "Mark as read", "inline-reply", "Reply"];
    let shown: u32 = connection
        .call_method(
            Some(NOTIFICATIONS),
            NOTIFICATIONS_PATH,
            Some(NOTIFICATIONS),
            "Notify",
            &(
                "Kwebbol",
                0u32,
                "kwebbol",
                announcement.title.as_str(),
                announcement.body.as_str(),
                actions,
                hints,
                -1i32,
            ),
        )
        .await?
        .body()
        .deserialize()?;
    while let Some(signal) = signals.try_next().await? {
        let header = signal.header();
        if header.message_type() != zbus::message::Type::Signal {
            continue;
        }
        let action = match header.member().map(|member| member.as_str()) {
            Some("ActionInvoked") => match signal.body().deserialize::<(u32, String)>() {
                Ok((id, action)) if id == shown => match action.as_str() {
                    "default" => Action::OpenChat(announcement.chat.clone()),
                    "mark-read" => Action::MarkRead(announcement.chat.clone()),
                    _ => continue,
                },
                _ => continue,
            },
            Some("NotificationReplied") => match signal.body().deserialize::<(u32, String)>() {
                Ok((id, text)) if id == shown => Action::Reply {
                    chat: announcement.chat.clone(),
                    text,
                },
                _ => continue,
            },
            Some("NotificationClosed") => match signal.body().deserialize::<(u32, u32)>() {
                Ok((id, _)) if id == shown => break,
                _ => continue,
            },
            _ => continue,
        };
        send.send(action).await.ok();
        break;
    }
    Ok(())
}

pub struct Tray {
    handle: ksni::blocking::Handle<Item>,
}

impl Tray {
    pub fn update(&self, snapshot: Snapshot) {
        let handle = self.handle.clone();
        crate::worker::run_later(move || {
            handle.update(move |tray: &mut Item| tray.snapshot = snapshot);
        });
    }
}

/**
 * @name start
 * @description Shows the tray icon; its menu actions arrive on the given channel. Returns None when no tray host is running.
 *
 * @example
 * let tray = start(Snapshot::default(), sender);
 */
pub fn start(snapshot: Snapshot, send: Sender<Action>) -> Option<Tray> {
    match (Item { snapshot, send }).spawn() {
        Ok(handle) => Some(Tray { handle }),
        Err(error) => {
            log::error!("no tray icon: {error}");
            None
        }
    }
}

/**
 * @name announce
 * @description Shows a desktop notification over D-Bus. Clicking it opens the chat, a message can be marked as read or answered, and a ringing call can be answered or declined.
 *
 * @example
 * announce(Announcement { title, body, chat, ringing: false, avatar: None }, sender, cx);
 */
pub fn announce(announcement: Announcement, send: Sender<Action>, _: &App) {
    std::thread::spawn(move || {
        let replied = !announcement.ringing
            && zbus::block_on(async {
                let Some(connection) = reply_server().await else {
                    return false;
                };
                if let Err(error) = announce_with_reply(&connection, &announcement, &send).await {
                    log::error!("could not show a notification: {error}");
                }
                true
            });
        if replied {
            return;
        }
        let mut notification = notify_rust::Notification::new();
        notification
            .appname("Kwebbol")
            .summary(&announcement.title)
            .body(&announcement.body)
            .icon("kwebbol")
            .action("default", "Open");
        if let Some(image) = notification_icon(announcement.avatar.as_deref()) {
            let (width, height) = image.dimensions();
            if let Ok(image) = notify_rust::Image::from_rgba(width as i32, height as i32, image.into_raw()) {
                notification.image_data(image);
            }
        }
        if announcement.ringing {
            notification
                .sound_name("phone-incoming-call")
                .action("answer", "Answer")
                .action("decline", "Decline");
        } else {
            notification.action("mark-read", "Mark as read");
        }
        let shown = notification.show();
        match shown {
            Ok(handle) => handle.wait_for_action(|action| match action {
                "answer" => {
                    send.send_blocking(Action::AnswerCall).ok();
                }
                "decline" => {
                    send.send_blocking(Action::EndCall).ok();
                }
                "default" => {
                    send.send_blocking(Action::OpenChat(announcement.chat)).ok();
                }
                "mark-read" => {
                    send.send_blocking(Action::MarkRead(announcement.chat)).ok();
                }
                _ => {}
            }),
            Err(error) => log::error!("could not show a notification: {error}"),
        }
    });
}

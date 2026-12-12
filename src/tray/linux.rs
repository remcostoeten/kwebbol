use async_channel::Sender;
use gpui_kit::App;
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem};
use ksni::{Category, Icon, MenuItem, Status, ToolTip};

use super::{Action, Announcement, Snapshot, pixmap, unread_label};

const SIZES: [u32; 4] = [22, 32, 44, 64];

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
        if self.snapshot.unread > 0 {
            Status::NeedsAttention
        } else {
            Status::Active
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        icons(false)
    }

    fn attention_icon_pixmap(&self) -> Vec<Icon> {
        icons(true)
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Kwebbol".into(),
            description: unread_label(self.snapshot.unread),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send.try_send(Action::Show).ok();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Open Kwebbol".into(),
                activate: Box::new(|tray: &mut Item| {
                    tray.send.try_send(Action::Show).ok();
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Notifications".into(),
                checked: self.snapshot.notifications,
                activate: Box::new(|tray: &mut Item| {
                    tray.send.try_send(Action::ToggleNotifications).ok();
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit Kwebbol".into(),
                activate: Box::new(|tray: &mut Item| {
                    tray.send.try_send(Action::Quit).ok();
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn icons(alert: bool) -> Vec<Icon> {
    SIZES
        .iter()
        .map(|&size| Icon {
            width: size as i32,
            height: size as i32,
            data: argb(pixmap(size, alert)),
        })
        .collect()
}

fn argb(mut pixels: Vec<u8>) -> Vec<u8> {
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.rotate_right(1);
    }
    pixels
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
            eprintln!("no tray icon: {error}");
            None
        }
    }
}

/**
 * @name announce
 * @description Shows a desktop notification over D-Bus; clicking it sends OpenChat for the chat.
 *
 * @example
 * announce(Announcement { title, body, chat, ringing: false }, sender, cx);
 */
pub fn announce(announcement: Announcement, send: Sender<Action>, _: &App) {
    std::thread::spawn(move || {
        let mut notification = notify_rust::Notification::new();
        notification
            .appname("Kwebbol")
            .summary(&announcement.title)
            .body(&announcement.body)
            .icon("internet-chat")
            .action("default", "Open");
        if announcement.ringing {
            notification.sound_name("phone-incoming-call");
        }
        let shown = notification.show();
        match shown {
            Ok(handle) => handle.wait_for_action(|action| {
                if action == "default" {
                    send.send_blocking(Action::OpenChat(announcement.chat)).ok();
                }
            }),
            Err(error) => eprintln!("could not show a notification: {error}"),
        }
    });
}

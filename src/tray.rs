use async_channel::Sender;
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem};
use ksni::{Category, Icon, MenuItem, Status, ToolTip};

#[derive(Clone, Debug)]
pub enum Action {
    Show,
    LaunchedAgain(String),
    OpenChat(String),
    ToggleNotifications,
    Quit,
}

#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    pub unread: usize,
    pub notifications: bool,
}

struct Item {
    snapshot: Snapshot,
    send: Sender<Action>,
}

const SIZES: [u32; 4] = [22, 32, 44, 64];
const SMOOTHING: u32 = 4;

fn pixmap(size: u32, alert: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut covered = 0.;
            let mut color = [0.; 3];
            for step in 0..SMOOTHING * SMOOTHING {
                let at = |pixel: u32, part: u32| {
                    (pixel as f32 + (part as f32 + 0.5) / SMOOTHING as f32) / size as f32
                };
                let sample = icon_color(at(x, step % SMOOTHING), at(y, step / SMOOTHING), alert);
                if let Some(sample) = sample {
                    covered += 1.;
                    for (total, channel) in color.iter_mut().zip(sample) {
                        *total += channel;
                    }
                }
            }
            let alpha = covered / (SMOOTHING * SMOOTHING) as f32 * 255.;
            let [r, g, b] = color.map(|total| (total / f32::max(covered, 1.)) as u8);
            data.extend_from_slice(&[alpha as u8, r, g, b]);
        }
    }
    data
}

fn icon_color(x: f32, y: f32, alert: bool) -> Option<[f32; 3]> {
    let within = |cx: f32, cy: f32, radius: f32| (x - cx).hypot(y - cy) <= radius;
    if alert && within(0.83, 0.17, 0.165) {
        return Some([228., 77., 58.]);
    }
    if alert && within(0.83, 0.17, 0.215) {
        return None;
    }
    if [0.28, 0.5, 0.72].into_iter().any(|dot| within(dot, 0.45, 0.07)) {
        return Some([24., 55., 38.]);
    }
    let (corner_x, corner_y) = ((x - 0.5).abs() - 0.25, (y - 0.45).abs() - 0.14);
    let in_bubble = corner_x.max(corner_y) <= 0.21 && corner_x.max(0.).hypot(corner_y.max(0.)) <= 0.21;
    let tail = (y - 0.78) / 0.19;
    let in_tail = (0. ..=1.).contains(&tail) && x >= 0.5 - tail * 0.1 && x <= 0.7 - tail * 0.3;
    if !in_bubble && !in_tail {
        return None;
    }
    let shade = ((x + y) / 1.6).min(1.);
    Some([185. - shade * 71., 244. - shade * 25., 208. - shade * 47.])
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "kwebbel".into()
    }

    fn title(&self) -> String {
        "Kwebbel".into()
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
        let description = match self.snapshot.unread {
            0 => "No unread chats".to_string(),
            1 => "1 unread chat".to_string(),
            n => format!("{n} unread chats"),
        };
        ToolTip {
            title: "Kwebbel".into(),
            description,
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send.try_send(Action::Show).ok();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Open Kwebbel".into(),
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
                label: "Quit Kwebbel".into(),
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
            data: pixmap(size, alert),
        })
        .collect()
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
 * @name notify
 * @description Shows a desktop notification over D-Bus; clicking it sends OpenChat for the chat.
 *
 * @example
 * notify("Lotte".into(), "Donderdag?".into(), "31612345678@s.whatsapp.net".into(), None, sender);
 */
pub fn notify(title: String, body: String, chat: String, sound: Option<&'static str>, send: Sender<Action>) {
    std::thread::spawn(move || {
        let mut notification = notify_rust::Notification::new();
        notification
            .appname("Kwebbel")
            .summary(&title)
            .body(&body)
            .icon("internet-chat")
            .action("default", "Open");
        if let Some(sound) = sound {
            notification.sound_name(sound);
        }
        let shown = notification.show();
        match shown {
            Ok(handle) => handle.wait_for_action(|action| {
                if action == "default" {
                    send.send_blocking(Action::OpenChat(chat)).ok();
                }
            }),
            Err(error) => eprintln!("could not show a notification: {error}"),
        }
    });
}

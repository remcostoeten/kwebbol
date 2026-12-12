#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{Tray, announce, start};

#[cfg(not(target_os = "linux"))]
mod desktop;
#[cfg(not(target_os = "linux"))]
pub use desktop::{Tray, announce, start};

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

pub struct Announcement {
    pub title: String,
    pub body: String,
    pub chat: String,
    pub ringing: bool,
}

fn unread_label(unread: usize) -> String {
    match unread {
        0 => "No unread chats".to_string(),
        1 => "1 unread chat".to_string(),
        n => format!("{n} unread chats"),
    }
}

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
            data.extend_from_slice(&[r, g, b, alpha as u8]);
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

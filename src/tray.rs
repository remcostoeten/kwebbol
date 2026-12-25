use std::sync::OnceLock;

use crate::model::{local_time, unix_seconds};
use crate::mute::until_label;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{Tray, announce, start};

#[cfg(not(target_os = "linux"))]
mod desktop;
#[cfg(not(target_os = "linux"))]
pub use desktop::{Tray, announce, start};

pub const MAX_UNREAD_ITEMS: usize = 5;
pub const MAX_TOOLTIP_CHATS: usize = 4;

const FIFTEEN_MINUTES: i64 = 15 * 60;
const ONE_HOUR: i64 = 60 * 60;
const ONE_DAY: i64 = 86_400;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotificationSnooze {
    Minutes15,
    Hour1,
    UntilTomorrow,
    Off,
}

impl NotificationSnooze {
    pub const ALL: [Self; 4] = [Self::Minutes15, Self::Hour1, Self::UntilTomorrow, Self::Off];

    /**
     * @name label
     * @description Menu label for this notification mute choice.
     *
     * @example
     * assert_eq!(NotificationSnooze::Hour1.label(), "Mute for 1 hour");
     */
    pub fn label(self) -> &'static str {
        match self {
            Self::Minutes15 => "Mute for 15 minutes",
            Self::Hour1 => "Mute for 1 hour",
            Self::UntilTomorrow => "Mute until tomorrow",
            Self::Off => "Turn off",
        }
    }

    /**
     * @name ends
     * @description When a timed notification mute started at `now` ends in unix seconds, or None when turning notifications off permanently.
     *
     * @example
     * assert_eq!(NotificationSnooze::Minutes15.ends(1_000), Some(1_900));
     */
    pub fn ends(self, now: i64) -> Option<i64> {
        match self {
            Self::Minutes15 => Some(now + FIFTEEN_MINUTES),
            Self::Hour1 => Some(now + ONE_HOUR),
            Self::UntilTomorrow => {
                let tomorrow_morning = local_time(now)
                    .date()
                    .succ_opt()
                    .and_then(|date| date.and_hms_opt(9, 0, 0))
                    .map(unix_seconds)
                    .filter(|&stamp| stamp > now);
                Some(tomorrow_morning.unwrap_or(now + ONE_DAY))
            }
            Self::Off => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadChat {
    pub id: String,
    pub name: String,
    pub unread: u32,
    pub preview: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallState {
    Ringing { name: String, video: bool },
    Active { name: String, muted: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnectionState {
    #[default]
    Online,
    Connecting,
    NotLinked,
    Syncing(Option<u32>),
    Error(String),
}

impl ConnectionState {
    /**
     * @name is_offline
     * @description Whether the tray icon should look dimmed because Kwebbol is not connected yet.
     *
     * @example
     * assert!(ConnectionState::Connecting.is_offline());
     */
    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Connecting | Self::NotLinked)
    }

    /**
     * @name status_label
     * @description Short status line for the tray menu and tooltip when Kwebbol is not simply online.
     *
     * @example
     * assert_eq!(ConnectionState::Syncing(Some(40)).status_label().as_deref(), Some("Syncing history (40%)"));
     */
    pub fn status_label(&self) -> Option<String> {
        match self {
            Self::Online => None,
            Self::Connecting => Some("Reconnecting…".to_string()),
            Self::NotLinked => Some("Not linked — open to scan QR".to_string()),
            Self::Syncing(Some(percent)) => Some(format!("Syncing history ({percent}%)")),
            Self::Syncing(None) => Some("Syncing history…".to_string()),
            Self::Error(message) => Some(format!("Error: {}", truncate(message, 60))),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    Show,
    Hide,
    ToggleWindow,
    LaunchedAgain(String),
    OpenChat(String),
    MarkRead(String),
    Reply { chat: String, text: String },
    NewChat,
    AnswerCall,
    EndCall,
    ToggleCallMute,
    SecondaryActivate,
    EnableNotifications,
    SnoozeNotifications(NotificationSnooze),
    ToggleNotificationPreviews,
    Quit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub unread: usize,
    pub unread_chats: Vec<UnreadChat>,
    pub notifications: bool,
    pub notifications_muted_until: Option<i64>,
    pub notification_previews: bool,
    pub window_active: bool,
    pub linked: bool,
    pub connection: ConnectionState,
    pub call: Option<CallState>,
}

pub struct Announcement {
    pub title: String,
    pub body: String,
    pub chat: String,
    pub ringing: bool,
    pub avatar: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum IconState {
    Normal = 0,
    Alert = 1,
    Offline = 2,
    InCall = 3,
    InCallMuted = 4,
}

impl IconState {
    pub const COUNT: usize = 5;

    pub fn index(self) -> usize {
        self as usize
    }
}

impl Snapshot {
    /**
     * @name icon_state
     * @description Visual state for the tray icon, prioritising calls over offline state and unread alerts.
     *
     * @example
     * assert_eq!(Snapshot::default().icon_state(), IconState::Normal);
     */
    pub fn icon_state(&self) -> IconState {
        match &self.call {
            Some(CallState::Active { muted: true, .. }) => IconState::InCallMuted,
            Some(CallState::Active { muted: false, .. } | CallState::Ringing { .. }) => IconState::InCall,
            None if self.connection.is_offline() => IconState::Offline,
            None if self.unread > 0 => IconState::Alert,
            None => IconState::Normal,
        }
    }

    /**
     * @name needs_attention
     * @description Whether the tray status should ask the desktop shell for attention.
     *
     * @example
     * assert!(!Snapshot::default().needs_attention());
     */
    pub fn needs_attention(&self) -> bool {
        self.unread > 0 || matches!(self.call, Some(CallState::Ringing { .. }))
    }

    /**
     * @name notifications_enabled
     * @description Whether notifications are currently active at `now`.
     *
     * @example
     * assert!(!Snapshot::default().notifications_enabled(1_000));
     */
    pub fn notifications_enabled(&self, now: i64) -> bool {
        self.notifications && self.notifications_muted_until.is_none_or(|until| until <= now)
    }

    /**
     * @name snooze_until
     * @description End timestamp of an active timed mute at `now`, if one is in effect.
     *
     * @example
     * assert_eq!(Snapshot::default().snooze_until(1_000), None);
     */
    pub fn snooze_until(&self, now: i64) -> Option<i64> {
        self.notifications
            .then_some(self.notifications_muted_until)
            .flatten()
            .filter(|&until| until > now)
    }

    /**
     * @name notifications_menu_label
     * @description Label for the Notifications submenu, showing when a mute ends when muted.
     *
     * @example
     * assert_eq!(Snapshot::default().notifications_menu_label(1_000), "Notifications (Off)");
     */
    pub fn notifications_menu_label(&self, now: i64) -> String {
        if let Some(until) = self.snooze_until(now) {
            format!("Notifications ({})", until_label(until, now))
        } else if !self.notifications {
            "Notifications (Off)".to_string()
        } else {
            "Notifications".to_string()
        }
    }

    /**
     * @name window_action_label
     * @description Label for the Show / Hide window menu entry.
     *
     * @example
     * assert_eq!(Snapshot::default().window_action_label(), "Show Kwebbol");
     */
    pub fn window_action_label(&self) -> &'static str {
        if self.window_active {
            "Hide Kwebbol"
        } else {
            "Show Kwebbol"
        }
    }

    /**
     * @name call_status_label
     * @description Status line for an incoming or active call, if there is one.
     *
     * @example
     * assert_eq!(Snapshot::default().call_status_label(), None);
     */
    pub fn call_status_label(&self) -> Option<String> {
        match &self.call {
            Some(CallState::Ringing { name, video: true }) => {
                Some(format!("Incoming video call: {}", truncate(name, 36)))
            }
            Some(CallState::Ringing { name, video: false }) => {
                Some(format!("Incoming call: {}", truncate(name, 36)))
            }
            Some(CallState::Active { name, muted: true }) => {
                Some(format!("In call with {} (muted)", truncate(name, 32)))
            }
            Some(CallState::Active { name, muted: false }) => {
                Some(format!("In call with {}", truncate(name, 36)))
            }
            None => None,
        }
    }

    /**
     * @name tooltip_description
     * @description Multi-line tray tooltip body combining call, connection, unread chats and mute state.
     *
     * @example
     * assert_eq!(Snapshot { notifications: true, ..Default::default() }.tooltip_description(1_000), "No unread chats");
     */
    pub fn tooltip_description(&self, now: i64) -> String {
        let mut lines = Vec::new();
        if let Some(call) = self.call_status_label() {
            lines.push(call);
        }
        if let Some(status) = self.connection.status_label() {
            lines.push(status);
        }
        if self.unread > 0 {
            lines.push(unread_label(self.unread));
            let shown = self.unread_chats.len().min(MAX_TOOLTIP_CHATS);
            for chat in self.unread_chats.iter().take(shown) {
                lines.push(tooltip_chat_line(chat, self.notification_previews));
            }
            if self.unread > shown {
                lines.push(format!("+ {} more", self.unread - shown));
            }
        } else if lines.is_empty() {
            lines.push(unread_label(0));
        }
        if let Some(until) = self.snooze_until(now) {
            lines.push(format!("Notifications muted ({})", until_label(until, now)));
        } else if !self.notifications {
            lines.push("Notifications off".to_string());
        }
        lines.join("\n")
    }
}

pub fn unread_label(unread: usize) -> String {
    match unread {
        0 => "No unread chats".to_string(),
        1 => "1 unread chat".to_string(),
        n => format!("{n} unread chats"),
    }
}

/**
 * @name chat_menu_label
 * @description Formats an unread chat entry for the tray menu with its unread count.
 *
 * @example
 * let chat = UnreadChat { id: "1".into(), name: "Lotte".into(), unread: 2, preview: None };
 * assert_eq!(chat_menu_label(&chat), "Lotte (2)");
 */
pub fn chat_menu_label(chat: &UnreadChat) -> String {
    format!("{} ({})", truncate(&chat.name, 36), chat.unread)
}

fn tooltip_chat_line(chat: &UnreadChat, show_preview: bool) -> String {
    let name = truncate(&chat.name, 28);
    let head = if chat.unread > 1 {
        format!("{name} ({})", chat.unread)
    } else {
        name
    };
    if show_preview
        && let Some(preview) = chat.preview.as_deref()
    {
        let preview = truncate(preview, 44);
        if !preview.is_empty() {
            return format!("{head}: {preview}");
        }
    }
    head
}

/**
 * @name truncate
 * @description Collapses whitespace to single spaces and shortens text to at most `max_chars` characters.
 *
 * @example
 * assert_eq!(truncate("hello   world", 8), "hello w…");
 */
pub fn truncate(text: &str, max_chars: usize) -> String {
    let normalized: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = normalized.chars();
    let mut out = String::new();
    for _ in 0..max_chars {
        let Some(ch) = chars.next() else {
            return normalized;
        };
        out.push(ch);
    }
    if chars.next().is_none() {
        return out;
    }
    out.pop();
    out.push('…');
    out
}

/**
 * @name escape_mnemonic
 * @description Doubles underscores so dbusmenu hosts show them literally instead of treating them as access keys.
 *
 * @example
 * assert_eq!(escape_mnemonic("john_doe"), "john__doe");
 */
pub fn escape_mnemonic(text: &str) -> String {
    text.replace('_', "__")
}

const SMOOTHING: u32 = 4;
const CACHED_SIZES: [u32; 5] = [22, 32, 36, 44, 64];

static PIXMAP_CACHE: [[OnceLock<Vec<u8>>; IconState::COUNT]; CACHED_SIZES.len()] = [
    [const { OnceLock::new() }; IconState::COUNT],
    [const { OnceLock::new() }; IconState::COUNT],
    [const { OnceLock::new() }; IconState::COUNT],
    [const { OnceLock::new() }; IconState::COUNT],
    [const { OnceLock::new() }; IconState::COUNT],
];

/**
 * @name cached_pixmap
 * @description Returns the RGBA pixmap for a standard tray icon size and state, rasterizing each combination at most once.
 *
 * @example
 * let pixels = cached_pixmap(32, IconState::Normal);
 * assert_eq!(pixels.len(), 32 * 32 * 4);
 */
pub fn cached_pixmap(size: u32, state: IconState) -> &'static [u8] {
    let size_index = CACHED_SIZES
        .iter()
        .position(|&candidate| candidate == size)
        .expect("cached_pixmap called with a non-standard tray icon size");
    PIXMAP_CACHE[size_index][state.index()]
        .get_or_init(|| pixmap(size, state))
        .as_slice()
}

pub fn pixmap(size: u32, state: IconState) -> Vec<u8> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut covered = 0.;
            let mut color = [0.; 3];
            for step in 0..SMOOTHING * SMOOTHING {
                let at = |pixel: u32, part: u32| {
                    (pixel as f32 + (part as f32 + 0.5) / SMOOTHING as f32) / size as f32
                };
                let sample = icon_color(at(x, step % SMOOTHING), at(y, step / SMOOTHING), state);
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

fn icon_color(x: f32, y: f32, state: IconState) -> Option<[f32; 3]> {
    let within = |cx: f32, cy: f32, radius: f32| (x - cx).hypot(y - cy) <= radius;
    let has_badge = matches!(state, IconState::Alert | IconState::InCall | IconState::InCallMuted);
    if has_badge && within(0.83, 0.17, 0.165) {
        return match state {
            IconState::Alert => Some([228., 77., 58.]),
            IconState::InCall => Some([46., 196., 102.]),
            IconState::InCallMuted => {
                let on_slash = ((x - 0.83) - (y - 0.17)).abs() <= 0.032 && within(0.83, 0.17, 0.115);
                Some(if on_slash { [38., 28., 16.] } else { [235., 158., 44.] })
            }
            _ => None,
        };
    }
    if has_badge && within(0.83, 0.17, 0.215) {
        return None;
    }
    if [0.28, 0.5, 0.72].into_iter().any(|dot| within(dot, 0.45, 0.07)) {
        return Some(match state {
            IconState::Offline => [74., 80., 77.],
            _ => [24., 55., 38.],
        });
    }
    let (corner_x, corner_y) = ((x - 0.5).abs() - 0.25, (y - 0.45).abs() - 0.14);
    let in_bubble = corner_x.max(corner_y) <= 0.21 && corner_x.max(0.).hypot(corner_y.max(0.)) <= 0.21;
    let tail = (y - 0.78) / 0.19;
    let in_tail = (0. ..=1.).contains(&tail) && x >= 0.5 - tail * 0.1 && x <= 0.7 - tail * 0.3;
    if !in_bubble && !in_tail {
        return None;
    }
    let shade = ((x + y) / 1.6).min(1.);
    match state {
        IconState::Offline => Some([148. - shade * 32., 154. - shade * 30., 150. - shade * 30.]),
        _ => Some([185. - shade * 71., 244. - shade * 25., 208. - shade * 47.]),
    }
}

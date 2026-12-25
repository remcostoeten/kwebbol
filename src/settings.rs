use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::palette::ColorTheme;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub notifications: bool,
    pub notifications_muted_until: Option<i64>,
    pub notification_previews: bool,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    pub auto_download_photos: bool,
    pub enter_sends: bool,
    pub convert_smileys: bool,
    pub large_text: bool,
    pub high_contrast: bool,
    pub theme: ColorTheme,
    pub microphone: String,
    pub zoom: u32,
    pub sidebar_width: Option<f32>,
    pub sidebar_collapsed: bool,
    pub recent_searches: bool,
    pub recent_emoji: Vec<String>,
    pub shortcuts: BTreeMap<String, String>,
    pub link_previews: bool,
    pub hide_read_receipts: bool,
    pub hide_online: bool,
    pub hide_typing: bool,
    pub keep_deleted: bool,
    pub keep_disappearing: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            notifications: true,
            notifications_muted_until: None,
            notification_previews: true,
            close_to_tray: true,
            start_minimized: false,
            auto_download_photos: true,
            enter_sends: true,
            convert_smileys: true,
            large_text: false,
            high_contrast: false,
            theme: ColorTheme::Sand,
            microphone: String::new(),
            zoom: 100,
            sidebar_width: None,
            sidebar_collapsed: false,
            recent_searches: true,
            recent_emoji: Vec::new(),
            shortcuts: BTreeMap::new(),
            link_previews: true,
            hide_read_receipts: false,
            hide_online: false,
            hide_typing: false,
            keep_deleted: false,
            keep_disappearing: false,
        }
    }
}

pub struct Shortcut {
    pub name: &'static str,
    pub label: &'static str,
    pub default: &'static str,
}

pub const MAIN_KEY: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };

pub const SHORTCUTS: [Shortcut; 30] = [
    Shortcut { name: "quit", label: "Quit Kwebbol", default: "ctrl-q" },
    Shortcut { name: "hide", label: "Close the window to the tray", default: "ctrl-w" },
    Shortcut { name: "search", label: "Search the chat list", default: "/" },
    Shortcut { name: "palette", label: "Search everything and run commands", default: "ctrl-k" },
    Shortcut { name: "save_search", label: "Save this search", default: "ctrl-s" },
    Shortcut { name: "find", label: "Search in this chat", default: "ctrl-f" },
    Shortcut { name: "next_chat", label: "Next chat", default: "alt-down" },
    Shortcut { name: "previous_chat", label: "Previous chat", default: "alt-up" },
    Shortcut { name: "attach", label: "Send a file", default: "ctrl-o" },
    Shortcut { name: "emoji", label: "Choose an emoji", default: "ctrl-e" },
    Shortcut { name: "voice", label: "Record a voice note", default: "ctrl-shift-r" },
    Shortcut { name: "settings", label: "Settings", default: "ctrl-," },
    Shortcut { name: "mute", label: "Mute or unmute this chat", default: "ctrl-shift-m" },
    Shortcut { name: "pin", label: "Pin or unpin this chat", default: "ctrl-shift-p" },
    Shortcut { name: "new_chat", label: "New chat", default: "ctrl-n" },
    Shortcut { name: "zoom_in", label: "Zoom in", default: "ctrl-=" },
    Shortcut { name: "zoom_out", label: "Zoom out", default: "ctrl--" },
    Shortcut { name: "zoom_reset", label: "Normal size", default: "ctrl-0" },
    Shortcut { name: "sidebar", label: "Collapse or expand the chat list", default: "ctrl-shift-b" },
    Shortcut { name: "about", label: "Changes and features", default: "ctrl-i" },
    Shortcut { name: "archive", label: "Archive or unarchive this chat", default: "ctrl-shift-a" },
    Shortcut { name: "chat_1", label: "Open chat 1 in the list", default: "shift-1" },
    Shortcut { name: "chat_2", label: "Open chat 2 in the list", default: "shift-2" },
    Shortcut { name: "chat_3", label: "Open chat 3 in the list", default: "shift-3" },
    Shortcut { name: "chat_4", label: "Open chat 4 in the list", default: "shift-4" },
    Shortcut { name: "chat_5", label: "Open chat 5 in the list", default: "shift-5" },
    Shortcut { name: "chat_6", label: "Open chat 6 in the list", default: "shift-6" },
    Shortcut { name: "chat_7", label: "Open chat 7 in the list", default: "shift-7" },
    Shortcut { name: "chat_8", label: "Open chat 8 in the list", default: "shift-8" },
    Shortcut { name: "chat_9", label: "Open chat 9 in the list", default: "shift-9" },
];

impl Settings {
    pub fn shortcut(&self, name: &str) -> String {
        self.shortcuts
            .get(name)
            .cloned()
            .or_else(|| {
                let shortcut = SHORTCUTS.iter().find(|shortcut| shortcut.name == name)?;
                Some(shortcut.default.replace("ctrl", &MAIN_KEY.to_lowercase()))
            })
            .unwrap_or_default()
    }
}

const RECENT_EMOJI: usize = 16;
const ZOOM_STEPS: [u32; 10] = [50, 67, 80, 90, 100, 110, 125, 150, 175, 200];
pub const SIDEBAR_RAIL: f32 = 76.;
pub const SIDEBAR_NARROWEST: f32 = 260.;
pub const SIDEBAR_WIDEST: f32 = 520.;
const SIDEBAR_SNAPS_BELOW: f32 = 180.;
const CONVERSATION_KEEPS: f32 = 320.;

/**
 * @name zoom_step
 * @description The next zoom percentage up or down, stopping at the smallest and largest one.
 *
 * @example
 * assert_eq!(zoom_step(100, true), 110);
 */
pub fn zoom_step(current: u32, larger: bool) -> u32 {
    let next = if larger {
        ZOOM_STEPS.into_iter().find(|step| *step > current)
    } else {
        ZOOM_STEPS.into_iter().rev().find(|step| *step < current)
    };
    next.unwrap_or(if larger { ZOOM_STEPS[ZOOM_STEPS.len() - 1] } else { ZOOM_STEPS[0] })
}

impl Settings {
    /**
     * @name sidebar_in
     * @description The width of the chat list in a window of the given width, both at 100% zoom.
     *
     * @example
     * let width = settings.sidebar_in(1280.);
     */
    pub fn sidebar_in(&self, window: f32) -> f32 {
        if self.sidebar_collapsed {
            return SIDEBAR_RAIL;
        }
        let usual = if window >= 1120. { 340. } else { 296. };
        let widest = (window - CONVERSATION_KEEPS).clamp(SIDEBAR_NARROWEST, SIDEBAR_WIDEST);
        self.sidebar_width.unwrap_or(usual).clamp(SIDEBAR_NARROWEST, widest)
    }

    /**
     * @name drag_sidebar
     * @description Moves the edge of the chat list. Below a certain width it snaps to a strip with only pictures.
     *
     * @example
     * settings.drag_sidebar(400.);
     */
    pub fn drag_sidebar(&mut self, width: f32) {
        self.sidebar_collapsed = width < SIDEBAR_SNAPS_BELOW;
        if !self.sidebar_collapsed {
            self.sidebar_width = Some(width.clamp(SIDEBAR_NARROWEST, SIDEBAR_WIDEST));
        }
    }

    /**
     * @name remember_emoji
     * @description Puts an emoji at the front of the recently used ones.
     *
     * @example
     * settings.remember_emoji("🙂");
     */
    pub fn remember_emoji(&mut self, glyph: &str) {
        self.recent_emoji.retain(|recent| recent != glyph);
        self.recent_emoji.insert(0, glyph.to_string());
        self.recent_emoji.truncate(RECENT_EMOJI);
    }

    /**
     * @name notifications_enabled
     * @description Whether notifications should fire at the given unix timestamp, accounting for timed mutes.
     *
     * @example
     * assert!(Settings::default().notifications_enabled(1_000));
     */
    pub fn notifications_enabled(&self, now: i64) -> bool {
        self.notifications && self.notifications_muted_until.is_none_or(|until| until <= now)
    }

    /**
     * @name snooze_until
     * @description When an active timed notification mute ends, in unix seconds.
     *
     * @example
     * assert_eq!(Settings::default().snooze_until(1_000), None);
     */
    pub fn snooze_until(&self, now: i64) -> Option<i64> {
        self.notifications
            .then_some(self.notifications_muted_until)
            .flatten()
            .filter(|&until| until > now)
    }

    /**
     * @name clear_expired_snooze
     * @description Removes a finished timed notification mute and reports whether anything changed.
     *
     * @example
     * let changed = settings.clear_expired_snooze(1_000);
     */
    pub fn clear_expired_snooze(&mut self, now: i64) -> bool {
        if self.notifications_muted_until.is_some_and(|until| until <= now) {
            self.notifications_muted_until = None;
            return true;
        }
        false
    }

    /**
     * @name toggle_notifications
     * @description Turns notifications off when currently active, or turns them back on and clears any timed mute.
     *
     * @example
     * settings.toggle_notifications(1_000);
     */
    pub fn toggle_notifications(&mut self, now: i64) {
        if self.notifications_enabled(now) {
            self.notifications = false;
            self.notifications_muted_until = None;
        } else {
            self.notifications = true;
            self.notifications_muted_until = None;
        }
    }
}

/**
 * @name settings_path
 * @description The settings file location.
 *
 * @example
 * let path = settings_path();
 */
pub fn settings_path() -> PathBuf {
    crate::folders::config_folder().join("settings.json")
}

/**
 * @name load
 * @description Reads the settings file, falling back to defaults when it is missing or unreadable.
 *
 * @example
 * let settings = load();
 */
pub fn load() -> Settings {
    let settings = read();
    apply(&settings);
    settings
}

/**
 * @name read
 * @description Reads the settings file like `load`, without changing what is on screen, so a background thread can use it.
 *
 * @example
 * let keep = read().keep_disappearing;
 */
pub fn read() -> Settings {
    let mut settings: Settings = std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    settings.zoom = settings.zoom.clamp(ZOOM_STEPS[0], ZOOM_STEPS[ZOOM_STEPS.len() - 1]);
    settings
}

/**
 * @name apply
 * @description Makes the text size, contrast, theme and zoom of these settings visible, without writing the file.
 *
 * @example
 * apply(&settings);
 */
pub fn apply(settings: &Settings) {
    crate::palette::set_ui_preferences(settings.large_text, settings.high_contrast, settings.theme, settings.zoom);
}

/**
 * @name save_to
 * @description Atomically writes settings to the given path.
 *
 * @example
 * save_to(Path::new("/tmp/kwebbol-settings.json"), &settings)?;
 */
pub fn save_to(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    let text = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    use std::io::Write;
    if let Err(error) = file.write_all(text.as_bytes()).and_then(|_| file.sync_all()) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    drop(file);
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

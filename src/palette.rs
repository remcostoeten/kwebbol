use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Pixels, Rgba, px as unscaled_px, rgb as gpui_rgb};
use serde::{Deserialize, Serialize};

use crate::model::Tint;

pub const UI_FONT: &str = if cfg!(target_os = "macos") {
    ".SystemUIFont"
} else if cfg!(target_os = "windows") {
    "Segoe UI"
} else {
    "Inter"
};

pub const CANVAS: u32 = 0x080808;
pub const SHEET: u32 = 0x0e0e0e;
pub const HOVER: u32 = 0x131313;
pub const FIELD: u32 = 0x141414;
pub const BAND: u32 = 0x161616;
pub const ACTIVE: u32 = 0x1b1b1b;
pub const NEST: u32 = 0x1f1f1f;
pub const LINE: u32 = 0x1f1f1f;
pub const FOCUS: u32 = 0x292929;
pub const ICON_HOVER: u32 = 0x222222;
pub const MENU: u32 = 0x181818;
pub const MENU_LINE: u32 = 0x262626;
pub const MENU_HOVER: u32 = 0x242424;
pub const QUIET_BADGE: u32 = 0x2e2e2e;
pub const FILE_ICON: u32 = 0x2c2c2c;
pub const KBD: u32 = 0x222222;
pub const WAVE: u32 = 0x4a4a4a;
pub const PENDING_TICK: u32 = 0x3a3a3a;
pub const FOCUS_RING: u32 = 0xffffff;

pub const PRIMARY: u32 = 0xe6e6e6;
pub const SECONDARY: u32 = 0xa6a6a6;
pub const TERTIARY: u32 = 0x999999;
pub const STRONG: u32 = 0xffffff;
pub const ACCENT: u32 = 0xe4e4e4;
pub const ACCENT_ACTIVE: u32 = 0xfefefe;
pub const ON_ACCENT: u32 = 0x0a0a0a;
pub const CHIP_COUNT_ON_ACCENT: u32 = 0x555555;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum ColorTheme {
    #[default]
    Sand = 0,
    Midnight = 1,
}

static LARGE_TEXT: AtomicBool = AtomicBool::new(false);
static HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);
static COLOR_THEME: AtomicU8 = AtomicU8::new(ColorTheme::Sand as u8);
static ZOOM_PERCENT: AtomicU32 = AtomicU32::new(100);

/**
 * @name set_ui_preferences
 * @description Applies the saved text, contrast, colour theme and zoom preferences to shared UI helpers.
 *
 * @example
 * set_ui_preferences(true, false, ColorTheme::Sand, 100);
 */
pub fn set_ui_preferences(large_text: bool, high_contrast: bool, theme: ColorTheme, zoom_percent: u32) {
    LARGE_TEXT.store(large_text, Ordering::Relaxed);
    HIGH_CONTRAST.store(high_contrast, Ordering::Relaxed);
    COLOR_THEME.store(theme as u8, Ordering::Relaxed);
    ZOOM_PERCENT.store(zoom_percent, Ordering::Relaxed);
    gpui_empty_states::set_scale(zoom_percent);
}

/**
 * @name zoom
 * @description How much larger than normal the interface is drawn.
 *
 * @example
 * let width = f32::from(viewport.width) / zoom();
 */
pub fn zoom() -> f32 {
    ZOOM_PERCENT.load(Ordering::Relaxed) as f32 / 100.
}

/**
 * @name px
 * @description A size in pixels that follows the zoom level. Every view uses this one instead of GPUI's own.
 *
 * @example
 * div().w(px(34.));
 */
pub fn px(size: f32) -> Pixels {
    unscaled_px(size * zoom())
}

/**
 * @name themed_rgb
 * @description Converts an application palette colour for the currently selected theme.
 *
 * @example
 * div().bg(themed_rgb(CANVAS));
 */
pub fn themed_rgb(color: u32) -> Rgba {
    gpui_rgb(theme_color(color))
}

fn theme_color(color: u32) -> u32 {
    if COLOR_THEME.load(Ordering::Relaxed) == ColorTheme::Midnight as u8 {
        return if color == TERTIARY && HIGH_CONTRAST.load(Ordering::Relaxed) {
            STRONG
        } else {
            color
        };
    }
    match color {
        CANVAS => 0xf5f0e6,
        SHEET | MENU => 0xfffcf6,
        HOVER | MENU_HOVER => 0xf0e8d9,
        FIELD => 0xf5efe4,
        BAND => 0xeee5d5,
        ACTIVE => 0xe9ddc9,
        NEST => 0xdccdb3,
        FOCUS | 0x303030 => 0xe2d0b1,
        ICON_HOVER => 0xe8ddca,
        MENU_LINE => 0xd4c4a7,
        QUIET_BADGE => 0xe4d7bf,
        FILE_ICON => 0xe8dcc8,
        WAVE => 0x9b8668,
        PENDING_TICK => 0x826d4d,
        FOCUS_RING => 0x322314,
        PRIMARY => 0x352a1c,
        SECONDARY => 0x65543a,
        TERTIARY => {
            if HIGH_CONTRAST.load(Ordering::Relaxed) {
                0x49371f
            } else {
                0x786447
            }
        }
        ACCENT => 0xd99a58,
        ACCENT_ACTIVE => 0xebb57f,
        ON_ACCENT => 0x2d1f10,
        CHIP_COUNT_ON_ACCENT => 0x60401f,
        0x191919 => 0xf3eadb,
        0x282828 => 0xf0dcc3,
        0x333333 => 0xe7d0b0,
        0x363636 => 0xf0e6d5,
        0x444444 => 0xe9d0b0,
        0x8c8c8c => 0xd99a58,
        _ => color,
    }
}

/**
 * @name apply_theme
 * @description Applies the selected colour theme to GPUI's shared component theme.
 *
 * @example
 * apply_theme(ColorTheme::Sand, cx);
 */
pub fn apply_theme(theme_choice: ColorTheme, cx: &mut App) {
    let mode = match theme_choice {
        ColorTheme::Sand => ThemeMode::Light,
        ColorTheme::Midnight => ThemeMode::Dark,
    };
    Theme::change(mode, None, cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = UI_FONT.into();
    theme.font_size = text_px(13.5);
    theme.focus_ring = true;
    theme.shadow = false;
    theme.colors.background = themed_rgb(CANVAS).into();
    theme.colors.foreground = themed_rgb(PRIMARY).into();
    theme.colors.muted_foreground = themed_rgb(tertiary()).into();
    theme.colors.caret = themed_rgb(PRIMARY).into();
    theme.colors.selection = themed_rgb(match theme_choice {
        ColorTheme::Sand => ACCENT,
        ColorTheme::Midnight => WAVE,
    })
    .into();
    theme.colors.input = themed_rgb(FIELD).into();
    theme.colors.border = themed_rgb(LINE).into();
    theme.colors.ring = themed_rgb(FOCUS_RING).into();
    theme.colors.scrollbar = themed_rgb(SHEET).into();
    theme.colors.scrollbar_thumb = themed_rgb(ICON_HOVER).into();
}

/**
 * @name text_px
 * @description Scales a UI text size according to the large-text preference.
 *
 * @example
 * div().text_size(text_px(14.));
 */
pub fn text_px(size: f32) -> Pixels {
    let scale = if LARGE_TEXT.load(Ordering::Relaxed) {
        1.2
    } else {
        1.
    };
    px(size * scale)
}

/**
 * @name tertiary
 * @description Returns the secondary text colour selected by the contrast preference.
 *
 * @example
 * let color = rgb(tertiary());
 */
pub fn tertiary() -> u32 {
    if HIGH_CONTRAST.load(Ordering::Relaxed) {
        STRONG
    } else {
        TERTIARY
    }
}

/**
 * @name tint_colors
 * @description Background and text colour for an avatar tint.
 *
 * @example
 * let (fill, ink) = tint_colors(Tint::Sage);
 */
pub fn tint_colors(tint: Tint) -> (Rgba, Rgba) {
    let (fill, ink) = match tint {
        Tint::Sand => (0x2a241c, 0xcdb593),
        Tint::Sage => (0x1f261d, 0xa9bd9c),
        Tint::Rose => (0x2a1f1f, 0xcfa6a2),
        Tint::Clay => (0x2a211b, 0xc9a183),
        Tint::Mauve => (0x271f25, 0xc2a2b8),
        Tint::Olive => (0x25251a, 0xbcba8c),
        Tint::Gray => (0x222222, 0xbdbdbd),
    };
    (gpui_rgb(fill), gpui_rgb(ink))
}

/**
 * @name member_color
 * @description A stable muted name colour for a group member.
 *
 * @example
 * let color = member_color("Priya");
 */
pub fn member_color(name: &str) -> Rgba {
    const INKS: [u32; 6] = [0xcfa6a2, 0xcdb593, 0xa9bd9c, 0xc2a2b8, 0xc9a183, 0xbcba8c];
    let hash = name.bytes().fold(7u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    if COLOR_THEME.load(Ordering::Relaxed) == ColorTheme::Sand as u8 {
        const SAND_INKS: [u32; 6] = [0x785044, 0x6a5735, 0x4d694b, 0x6f4f68, 0x80563c, 0x66612f];
        let index = hash as usize % SAND_INKS.len();
        gpui_rgb(SAND_INKS[index])
    } else {
        gpui_rgb(INKS[(hash as usize) % INKS.len()])
    }
}

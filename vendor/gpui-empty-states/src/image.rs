use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{Image, ImageFormat, Rgba};

use crate::colors::{EmptyStateColors, mix};
use crate::illustrations::Illustration;

const INFO: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="{{255}}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/></svg>"#;
const CHEVRON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="{{255}}" stroke-width="1.5"><path d="m9 6 6 6-6 6"/></svg>"#;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Illustration(Illustration),
    Info,
    Chevron,
}

type Cache = Mutex<HashMap<(Key, u32, u32), Arc<Image>>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn hex(color: Rgba) -> u32 {
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    channel(color.r) << 24 | channel(color.g) << 16 | channel(color.b) << 8 | channel(color.a)
}

fn css(color: Rgba) -> String {
    let value = hex(color);
    let alpha = value & 0xff;
    if alpha == 0xff {
        format!("#{:06x}", value >> 8)
    } else {
        format!(
            "rgba({},{},{},{:.3})",
            value >> 24,
            (value >> 16) & 0xff,
            (value >> 8) & 0xff,
            alpha as f32 / 255.
        )
    }
}

fn paint(template: &str, foreground: Rgba, surface: Rgba) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let Some(end) = rest[start..].find("}}") else {
            break;
        };
        let level: f32 = rest[start + 2..start + end].parse().unwrap_or(255.);
        out.push_str(&rest[..start]);
        out.push_str(&css(mix(foreground, surface, level / 255.)));
        rest = &rest[start + end + 2..];
    }
    out.push_str(rest);
    out
}

fn image(key: Key, template: &str, foreground: Rgba, surface: Rgba) -> Arc<Image> {
    let id = (key, hex(foreground), hex(surface));
    let mut cache = cache().lock().unwrap_or_else(|poison| poison.into_inner());
    cache
        .entry(id)
        .or_insert_with(|| {
            let svg = paint(template, foreground, surface);
            Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
        })
        .clone()
}

pub(crate) fn illustration(illustration: Illustration, colors: &EmptyStateColors) -> Arc<Image> {
    image(
        Key::Illustration(illustration),
        illustration.template(),
        colors.foreground,
        colors.surface,
    )
}

pub(crate) fn info(color: Rgba) -> Arc<Image> {
    image(Key::Info, INFO, color, color)
}

pub(crate) fn chevron(color: Rgba) -> Arc<Image> {
    image(Key::Chevron, CHEVRON, color, color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::rgb;

    #[test]
    fn paints_levels_between_foreground_and_surface() {
        let svg = paint(
            r#"<path fill="{{255}}" stroke="{{0}}"/><path fill="{{51}}"/>"#,
            rgb(0xffffff),
            rgb(0x000000),
        );
        assert_eq!(
            svg,
            r##"<path fill="#ffffff" stroke="#000000"/><path fill="#333333"/>"##
        );
    }

    #[test]
    fn every_template_is_fully_painted() {
        for illustration in Illustration::ALL {
            let svg = paint(illustration.template(), rgb(0xededed), rgb(0x0a0a0a));
            assert!(
                !svg.contains("{{"),
                "{illustration:?} has an unpainted color"
            );
            assert!(svg.starts_with("<svg"), "{illustration:?} is not an svg");
        }
    }
}

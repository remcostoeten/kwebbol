use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
    thread::JoinHandle,
};

use anyhow::Result;
use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, Hsla, LineLayout,
    MissingGlyphSink, Pixels, PlatformTextSystem, RenderGlyphParams, Size, TextRenderingMode,
};
use gpui_wgpu::CosmicTextSystem;
use parking_lot::Mutex;

/// Scans the installed fonts on another thread, so that connecting to the display server and
/// opening the window do not wait for it. The first call that needs a font does.
pub(crate) struct BackgroundTextSystem {
    loading: Mutex<Option<JoinHandle<CosmicTextSystem>>>,
    loaded: OnceLock<CosmicTextSystem>,
    system_font_fallback: &'static str,
}

impl BackgroundTextSystem {
    pub(crate) fn new(system_font_fallback: &'static str) -> Self {
        let loading = std::thread::Builder::new()
            .name("font-scan".into())
            .spawn(move || match font_index_path() {
                Some(index) => CosmicTextSystem::new_with_index(system_font_fallback, index),
                None => CosmicTextSystem::new(system_font_fallback),
            })
            .ok();
        Self {
            loading: Mutex::new(loading),
            loaded: OnceLock::new(),
            system_font_fallback,
        }
    }

    fn get(&self) -> &CosmicTextSystem {
        self.loaded.get_or_init(|| {
            let loading = self.loading.lock().take();
            loading
                .and_then(|loading| loading.join().ok())
                .unwrap_or_else(|| CosmicTextSystem::new(self.system_font_fallback))
        })
    }
}

fn font_index_path() -> Option<std::path::PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache"))
        })?;
    Some(cache.join("kwebbel/font-index"))
}

impl PlatformTextSystem for BackgroundTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        self.get().add_fonts(fonts)
    }

    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.get().set_missing_glyph_sink(sink)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.get().all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        self.get().font_id(descriptor)
    }

    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.get().prewarm_fonts(font_ids)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.get().font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        self.get().typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.get().advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.get().glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.get().glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.get().rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.get().layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.get().recommended_rendering_mode(font_id, font_size)
    }

    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.get().glyph_dilation_for_color(color)
    }
}

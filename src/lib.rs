pub mod about;
mod assets;
pub mod audio;
pub mod autostart;
mod call;
pub mod call_audio;
pub mod cards;
pub mod commands;
pub mod connection;
pub mod db;
pub mod devices;
pub mod emoji;
pub mod files;
mod folders;
pub mod formatting;
pub mod group_events;
pub mod images;
pub mod incoming;
pub mod links;
pub mod logging;
pub mod marked;
pub mod player;
pub mod mentions;
pub mod model;
mod palette;
pub mod placeholder;
pub mod places;
pub mod plus;
mod programs;
pub mod receipts;
pub mod renamed;
pub mod running;
pub mod search;
mod search_index;
pub mod searches;
pub mod security;
pub mod settings;
pub mod smileys;
pub mod stickers;
mod store;
pub mod suggest;
pub mod tray;
mod ui;
pub mod video;
pub mod voice;
mod wa;
mod worker;
pub mod mute;
pub mod link_preview;

use std::sync::Arc;

use gpui_kit::*;

use crate::ui::app::Messenger;

const APP_ID: &str = "com.remcostoeten.kwebbol";

/**
 * @name run
 * @description Starts Kwebbol, or prints the version when asked to with --version.
 *
 * @example
 * kwebbol::run();
 */
pub fn run() {
    if matches!(std::env::args().nth(1).as_deref(), Some("--version" | "-V")) {
        println!("Kwebbol {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if !autostart::launched_at_login() && running::hand_over(&running::socket_path(), &running::Launch::current()) {
        return;
    }
    logging::start();
    let app = application().with_assets(assets::Assets);
    #[cfg(target_os = "macos")]
    app.on_reopen(ui::app::show_windows);
    store::preload();
    app.run(|cx| {
        init(cx);
        cx.set_quit_mode(QuitMode::LastWindowClosed);
        cx.on_app_quit(|_| {
            store::remove_opened_files();
            async {}
        })
        .detach();
        #[cfg(not(target_os = "linux"))]
        cx.set_app_identity(APP_ID, "Kwebbol");
        #[cfg(target_os = "windows")]
        cx.on_app_quit(|_| {
            running::stop_listening(&running::socket_path());
            async {}
        })
        .detach();
        renamed::move_settings();
        let settings = settings::load();
        #[cfg(target_os = "linux")]
        autostart::replace_former_entry(settings.start_minimized);
        palette::apply_theme(settings.theme, cx);
        ui::app::bind_shortcuts(&settings, cx);
        #[cfg(target_os = "macos")]
        ui::app::fill_menu_bar(cx);
        cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
        let icon = Arc::new(
            image::load_from_memory(include_bytes!("../assets/kwebbol.png"))
                .expect("valid Kwebbol application icon")
                .to_rgba8(),
        );
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Kwebbol".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(960.), px(560.))),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("kwebbol".into()),
            icon: Some(icon),
            ..Default::default()
        };
        let opened = open_window(options, cx, |window, cx| {
            cx.new(|cx| Messenger::new(settings, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                log::error!("could not open the window: {error}");
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

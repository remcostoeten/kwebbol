# Patched crates

The crates in this folder replace the ones from crates.io. `[patch.crates-io]` in `Cargo.toml` lists five of them, and `gpui-empty-states` is a path dependency. Each started as the published crate of the version below, so a diff against that release shows the whole patch:

```sh
diff -ru ~/.cargo/registry/src/index.crates.io-*/gpui-pre-0.3.16/src vendor/gpui-pre/src
```

When you move to a newer version, copy it in again, apply what is listed here and update this file.

## gpui-pre 0.3.16

- `src/app.rs` has its own `DropGuard`, because `std::mem::DropGuard` is unstable and Kwebbol builds with stable Rust.

## gpui-pre-macros 0.3.16

- `src/derive_inspector_reflection.rs` uses `strip_prefix` instead of the unstable `str::trim_prefix`.

## gpui-pre-linux 0.3.16

- Builds with stable Rust: `strip_prefix` instead of `str::trim_prefix` (`src/linux/platform.rs`).
- Faster start: fonts are scanned on another thread and the result is kept in `~/.cache/kwebbol/font-index` (`src/linux/text_system.rs`), and the GPU is prepared in the background (`src/linux/platform.rs`).
- Starting Kwebbol a second time focuses its window on Wayland. `set_activation_token` passes on the token of the launcher (`src/gpui_linux.rs`, `src/linux.rs`, `src/linux/wayland/window.rs`).
- `Shift` with a number key works on every keyboard layout, because bindings see the digit and not the symbol it types (`src/linux/platform.rs`).
- Copied files can be pasted into a chat. The clipboard reads `text/uri-list` on Wayland and X11 (`src/linux/wayland/clipboard.rs`, `src/linux/x11/clipboard.rs`).

## gpui-pre-wgpu 0.3.16

Faster start.

- The Vulkan device and the pipelines are made on a background thread before the first window, and the pipelines compile side by side (`src/wgpu_context.rs`, `src/wgpu_renderer.rs`, `src/gpui_wgpu.rs`).
- `CosmicTextSystem::new_with_index` uses the font index of `cosmic-text` (`src/cosmic_text_system.rs`).
- The benchmark is left out.

## cosmic-text 0.19.0

Faster start, and less work for text that needs a fallback font.

- The result of the font scan is kept in a file and used while the font folders do not change (`src/font/index.rs`, `FontSystem::new_with_index`).
- The weight axis of each font is read once, on several threads, instead of again for every new weight (`src/font/system.rs`).
- For a word that no preset fallback can draw, only fonts with a glyph for it are tried (`src/font/system.rs`, `src/font/fallback/mod.rs`).
- Tests, benchmarks and their dependencies are left out.

## gpui-empty-states 0.1.1

This one is not taken from crates.io, because the published releases up to 0.2.0 need changes:

- They require `gpui-pre` `=0.3.10` and Kwebbol uses 0.3.16. A second copy of GPUI does not work with the app's views.
- `set_scale` makes empty states follow the zoom level (`src/lib.rs`).
- The illustration editor and its dependencies are left out.

Take it from crates.io once a release accepts the app's `gpui-pre` version and can be scaled.

## The rcgen pin

`Cargo.toml` pins `rcgen` to `=0.14.10`. Since 0.14.11 its default key is P-384, which `rtc-dtls` 0.21.1 cannot use, so calls cannot connect.

`rtc-dtls` 0.21.5 asks for P-256 itself, but `whatsapp-rust` 0.8.0 requires exactly 0.21.1. Remove the `rcgen` line from `Cargo.toml` when Kwebbol moves to `whatsapp-rust` 0.9, which names P-256 when it makes the call certificate.

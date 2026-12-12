<h1 align="center">gpui-empty-states</h1>

Empty states with animated isometric illustrations for [GPUI](https://www.gpui.rs), the Rust UI framework behind Zed.

<p align="center">
  <a href="https://crates.io/crates/gpui-empty-states"><img src="https://shieldcn.dev/crates/gpui-empty-states.svg?font=jetbrains-mono" alt="crates.io" /></a>
  <img src="https://shieldcn.dev/github/remcostoeten/gpui-empty-states/license.svg?font=jetbrains-mono" alt="license" />
  <img src="https://shieldcn.dev/badge/core-Rust-black.svg?font=jetbrains-mono&logo=rust" alt="core: Rust" />
  <img src="https://shieldcn.dev/badge/UI-GPUI-black.svg?font=jetbrains-mono&logo=false" alt="UI: GPUI" />
  <img src="https://shieldcn.dev/badge/web-WebAssembly-black.svg?font=jetbrains-mono&logo=webassembly" alt="web: WebAssembly" />
</p>

<p align="center"><img src="docs/loops.gif" alt="The fourteen illustrations in a GPUI window, each playing its loop: sheets float, cubes lift, chart bars grow and a key swings on its ring" width="100%" /></p>
<p align="center"><sub>Recorded from a native GPUI window on Linux.</sub></p>

One `EmptyState` element takes a title, a description, an illustration, action buttons, a help link and quick guides, in a compact or a full-page size. It is a `RenderOnce` element, so it goes anywhere a `div` goes.

- **Fourteen illustrations**, from stacked records and isometric cubes to an empty inbox, a lost connection and three key variants.
- Illustrations are recolored from your palette at runtime, so they fit any theme without asset files or an `AssetSource`.
- The light or dark palette follows the window appearance unless you pass your own colors.
- An optional entrance rises or fades each part in, and an optional loop keeps the illustration moving at a speed you set: sheets float, bars grow, a key swings on its ring.
- Children are added to the action row, so your own buttons sit next to the built-in ones.

The [package page](https://www.remcostoeten.nl/packages/gpui-empty-states) has every illustration with its Rust code, and the editor running in the browser as WebAssembly.

<p align="center"><img src="docs/preview.png" alt="The gallery example in the dark and the light palette: a full-page empty state with the projects illustration, two actions, a help link and two quick guides" width="100%" /></p>

## Install

```bash
cargo add gpui-empty-states
```

It depends on `gpui-pre` 0.3.10, the GPUI release that `gpui-kit` and `gpui-component` 0.8 use. An app on another GPUI version gets two copies of GPUI and its elements will not mix.

## Usage

```rust
use gpui_empty_states::{
    EmptyState, EmptyStateAction, EmptyStateGuide, EmptyStateLink, EmptyStateSize, Illustration,
    IllustrationLoop,
};

EmptyState::new("projects", "No projects to show")
    .description("Create a project or start from a template.")
    .illustration(Illustration::Projects)
    .size(EmptyStateSize::Lg)
    .animated(true)
    .looping(IllustrationLoop::Float)
    .action(EmptyStateAction::new("new", "New project").on_click(|_, _, cx| create_project(cx)))
    .action(EmptyStateAction::new("templates", "Explore templates").secondary())
    .link(EmptyStateLink::new("Learn more").on_click(|_, _, cx| cx.open_url("https://example.com")))
    .guides([
        EmptyStateGuide::new("import", "Import a repository"),
        EmptyStateGuide::new("cli", "Deploy from the command line"),
    ])
```

Pass `.colors(EmptyStateColors::new(background, foreground, muted, border))` to use your app's colors. `.surface(color)` on the palette sets the fill of the illustration faces when the empty state sits on a card instead of the page.

`.entrance(EmptyStateEntrance::Fade)` fades the parts in where they stand; `.animated(true)` is the rising entrance. `.illustration_scale(1.5)` draws the illustration larger or smaller than its own size.

`.looping(..)` plays the loops of the illustrations, and `.loop_speed(2.)` plays them faster or slower.

`Artwork::new("inbox-art", Illustration::Inbox).scale(0.5)` draws an illustration on its own, for a thumbnail or a card, with the same colors and loops. `Float`, `Spread` and `Pulse` move Records and Projects differently; the other illustrations have one loop and play it for every variant. A looping illustration is drawn as a stack of single-color layers, up to 94 for `KeyMatrix`, and redraws the window every frame while it is visible. Without `.looping(..)`, or when the system asks for reduced motion, it stays one static image.

## Editor

The crate ships an editor behind the `editor` feature: pick an illustration, set the options and copy the Rust.

<p align="center"><img src="docs/editor.png" alt="The editor in the dark palette: a contact sheet of the fourteen illustrations on the left with crop marks around the selected one, the empty state in the middle above a code panel with Install, main.rs and Snippet tabs, and an inspector with layout, drawing size, entrance, loop, speed, parts and palette on the right" width="100%" /></p>

```bash
cargo install gpui-empty-states --features editor
gpui-empty-states-editor            # open it in the dark palette
gpui-empty-states-editor --light    # open it in the light palette
```

The contact sheet on the left shows the fourteen illustrations as drawings. The selected one plays its loop and the others wake up under the pointer. The inspector on the right sets the layout, the size of the drawing, the entrance, the loop and its speed, which parts are shown and the palette. The panel under the stage has three tabs, syntax highlighted, with a button that copies the open one:

- **Install** lists the commands from an empty folder to a running window: `cargo new`, the three `cargo add` lines and `cargo run`.
- **main.rs** is the whole program for the current settings, with the view, the window and `fn main`.
- **Snippet** is only the builder call, for an app that already runs on GPUI.

Hide folds the panel down to its tab bar so the stage gets the full height. In a narrow window the contact sheet becomes a strip along the top and the inspector moves under the stage.

Without the feature the crate depends on `gpui-pre` alone. The editor adds `gpui-pre-platform` and the Geist fonts in `assets/fonts`, which are under the SIL Open Font License in the same folder.

## Development

Rust 2024.

```bash
cargo test                             # check the templates, the loops and the motion math
cargo run --example gallery            # open every illustration in one window
cargo run --example gallery -- --light # the same in the light palette
cargo run --features editor            # open the editor
cargo test --features editor           # also check the code the editor writes
bin/build-web                          # build the editor for the browser into web/dist
```

`src/illustrations` and `src/motions.rs` are generated. The illustrations are drawn once as the [React empty states](https://www.remcostoeten.nl/packages/empty-states). A script renders them in headless Chrome, replaces each color with a mix level between the foreground and the surface, and reads the keyframes, durations and delays Chrome reports for every animated element. That generator lives with the React component, not in this repository. Marching dashes and lines that draw themselves are not ported, because GPUI cannot animate a stroke; those lines fade in instead.

The editor is `src/editor.rs` and its highlighter is `src/editor/syntax.rs`. The same code builds for the browser as WebAssembly, where GPUI draws on a canvas with WebGPU or WebGL2. That build runs on the [package page](https://www.remcostoeten.nl/packages/gpui-empty-states#browser). It needs the `wasm32-unknown-unknown` target, `wasm-bindgen` at the version in `Cargo.lock` and `wasm-opt` from Binaryen. Set `WASM_BINDGEN` and `WASM_OPT` when the tools are not on the `PATH`. A browser build has no system fonts, which is why the editor loads its own.

<br/>

xxx,<br/>
[Remco Stoeten](https://remcostoeten.com)<br/>
<small>MIT</small>

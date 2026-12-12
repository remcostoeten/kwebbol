---
name: build-ui
description: The rules for views, controls, colours, shortcuts, focus and redraws in this GPUI app. Use before adding or changing anything the user sees or presses, such as a button, menu, dialog, list, message bubble, setting, shortcut, icon, colour, label or empty state, and when the interface feels slow, looks off in one theme, or cannot be used with the keyboard.
---

# Build UI

Find the closest existing control in `src/ui/` and follow it. A new look for something that already exists is a bug.

Also load `gpui-app` when it is available. It covers GPUI in general. This skill covers this app and wins where they differ.

## Sizes and colours

- Import `px` from `crate::palette`, not from GPUI. It follows the zoom level.
- Use `text_px` for text sizes and line heights, so that large text works.
- Wrap colours in `themed_rgb` and use the named constants in `src/palette.rs`. Use `tertiary()` instead of `TERTIARY`, because it follows the contrast setting.
- The constants are the dark colours. `theme_color` maps each one to the light theme. A new constant without an entry there keeps its dark colour in the light theme.
- Icons are inline SVGs in `src/assets.rs`, drawn with `icon()`. Match the stroke width of the others.

## States

- Show hover, focus, pressed and selected by changing the background or the text colour. Do not add rings, outlines or shadows. `icon_button` has an older focus border. Do not copy it.
- Nothing may move when a state changes. Reserve the space.
- Show the result of an action in the same frame. Do not wait for the database or WhatsApp.
- Ask for confirmation in place, like "Delete for everyone", not in a dialog.

## Keyboard

The owner types on a 60% keyboard, which has no function keys, Home, End, Page Up, Page Down or Menu key. Those keys may never be the only route.

- Wrap clickable elements in `pressable` from `src/ui/parts.rs`. It adds the role, the screen reader label, `Tab` and the focus colour.
- `Enter` and `Space` press the focused control. In lists, the arrow keys move and `Enter` chooses.
- `Escape` closes the topmost thing only, and the focus returns to where it was. The order is in `on_key` in `src/ui/app.rs`. Add a new layer there.
- A dialog keeps the focus inside with `focus_trap`.
- An action that people use often gets a shortcut: add it to `SHORTCUTS` in `src/settings.rs` and to `bind_shortcuts` in `src/ui/app.rs`, and update the array length in both. Check that the keys are free and do not type a character.
- Something that appears on hover must also appear on focus.
- Labels say what happens: "Remove photo.jpg", not "Remove" or "Button".

Walk through the feature without a mouse: reach it, use it, cancel it, and keep typing in the message field.

## Redraws

- GPUI skips a `.cached()` view only when no cached view around it is being redrawn. A cached view inside a cached view that redraws is drawn again in full. Keep a view that changes often beside a heavy view, not around it.
- `cx.notify()` on a view redraws that view. Notify the smallest one that changed.
- An observer of `Store` runs on every store change. Compare a revision before doing work.
- When the items of a `ListState` change, use `splice` for the changed range. `reset` loses the scroll position.
- Prepare text, dates and sorted lists when the data changes, not in `render`.
- Guard background results: check that the chat, the search or the generation is still the current one before applying them.

## Text in the app

- Plain sentences. Say what happened and what to do, such as "Could not save the file. Check if there is space left."
- Sentence case, no exclamation marks, no technical terms.
- An empty list explains itself with `EmptyState` from `gpui_empty_states`.

## Before you are done

- Midnight and Sand theme
- Zoom at 50% and 200%, large text, high contrast
- The narrowest window (960 by 560) and the chat list collapsed to pictures
- A long name, a message without spaces, emoji, an empty list, a list of thousands
- Offline, and while history syncs
- Keyboard only

Reason through these from the code. Use `try-window` for what you cannot judge that way.

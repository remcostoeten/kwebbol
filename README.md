<p align="center">
  <img src="assets/kwebbel.png" width="88" alt="Kwebbel icon" />
</p>

<h1 align="center">Kwebbel</h1>

**Kwebbel** *(noun)* /ˈkʋɛbəl/, *Dutch, informal for chatter or a chatterbox.*

A desktop client for WhatsApp built in Rust.

Current version: `0.1.0-alpha.7`.

Kwebbel connects to WhatsApp, keeps a local message database, and displays chats in a native desktop window.

- Link a WhatsApp account with the pairing QR code.
- Search contacts and start new chats.
- Search text across the full stored history of the open chat.
- Send messages, files, photos and voice notes.
- Call one person at a time with audio.
- Post a text status to the contacts you pick.
- Keep the window available from the system tray.

## Usage

Start Kwebbel. On the first launch, scan the pairing QR code from WhatsApp on your phone under **Linked devices**. Kwebbel syncs chats after linking.

Use the sidebar to select a chat or search for a contact. Press `Ctrl+F` to search the open chat. Press `Enter` or `Shift+Enter` to move between matches.

Open **Settings** with the gear at the top of the chat list, or with `Ctrl+,`, to enable 20% larger text or brighter secondary text. Accessibility switches can be reached with `Tab` and toggled with `Enter` or `Space`.

Press `Ctrl` and `+` or `-` to zoom the whole window, and `Ctrl+0` for the normal size. Drag the edge of the chat list to change its width. Below a certain width it shows only pictures. `Ctrl+Shift+B` does the same from the keyboard, and double-clicking the edge restores the normal width.

Press `Ctrl+I` for the latest changes and a list of what Kwebbel covers compared with WhatsApp. The same page opens from **Settings**.

Choose and test your microphone under **Microphone and camera** in Settings. The choice applies to calls and voice notes. You can test your camera there too, but Kwebbel does not use it for anything else.

The **Theme** setting switches between the warm Sand palette and the dark Midnight palette. Run `kwebbel --version` to print the app version.

To call someone, open the chat and choose the phone button. Incoming calls appear at the top of the window, where you can answer, decline, mute or hang up. A video call can be answered with audio only. Group calls are not supported.

To send a voice note, choose the microphone next to the message field or press `Ctrl+Shift+R`. You can pause, listen back, continue, delete or send. `Escape` pauses the recording. A paused recording stays in its chat until you send it, delete it or quit Kwebbel.

To send files, use the plus next to the message field, press `Ctrl+O`, drop them on the chat or paste them. They wait above the message field until you send. Text you type goes along with the first file. H.264 MP4 videos and GIFs play in the chat of the other person, which needs `ffmpeg` and `ffprobe`. Other videos are sent as files.

To add an emoji, type a smiley such as `:-)`, type `:` and part of its name, or press `Ctrl+E` to search all of them. `Tab` or `Enter` inserts the selected name. Smileys can be left as text under **Convert smileys** in Settings.

To post a status, choose the status button next to **New chat**, write the text and pick who can see it. Kwebbel does not show statuses from other people.

When close-to-tray is enabled, closing the window hides it in the tray. Choose **Quit** from the tray menu to exit. **Start minimized at login** starts Kwebbel in the tray when you log in. Opening it yourself always shows the window. If the same build is already running, its window is shown instead of starting a second one.

## Privacy

On Unix, Kwebbel stores its WhatsApp session and message database in `$XDG_DATA_HOME/kwebbel` or `~/.local/share/kwebbel`. Downloaded media is cached in `$XDG_CACHE_HOME/kwebbel/media` or `~/.cache/kwebbel/media`. Kwebbel sets the app directories to mode `0700` and the database and cached media files to `0600`. The app connects to WhatsApp to link, sync, call and send messages.

Both databases are encrypted with SQLCipher and cached media with XChaCha20-Poly1305. The key is created on first use and kept in the system keyring, so Kwebbel needs a running keyring such as GNOME Keyring or KWallet. Without that key the local messages cannot be read. Data from an older version is encrypted on the first start, after the older version has been closed. A file you open in another app is decrypted to the temporary folder and removed the next time Kwebbel starts.

## Development

Kwebbel uses Rust edition 2024 and requires a Rust toolchain that supports it. Building also needs CMake, Perl and the development files of ALSA and D-Bus. Voice notes need `ffmpeg` and `ffplay` at runtime, sending videos and GIFs needs `ffmpeg` and `ffprobe`, and the camera test needs `ffmpeg`.
Versions follow Semantic Versioning. Alpha releases use the `0.x.y-alpha.n` form; the Cargo package version is the source of truth. Each version has an entry in [CHANGELOG.md](CHANGELOG.md), which the app shows.

```bash
cargo run --release # Build and launch Kwebbel
cargo build --release # Build the optimized application
cargo build --profile dist # Build with link-time optimization, slower to compile
cargo test # Run the storage, encryption, settings and call audio tests
```

xxx,<br/>
[Remco Stoeten](https://remcostoeten.com)<br/>
<small>License not specified</small>

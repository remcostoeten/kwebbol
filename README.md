<p align="center">
  <img src="assets/kwebbol.png" width="88" alt="Kwebbol icon" />
</p>

<h1 align="center">Kwebbol</h1>

The name comes from *kwebbelen*, Dutch for chattering.

A desktop client for WhatsApp built in Rust.

Current version: `0.1.0-alpha.8`.

Kwebbol connects to WhatsApp, keeps a local message database, and displays chats in a native desktop window.

- Link a WhatsApp account with the pairing QR code, or with a code for your phone number.
- Search contacts and start new chats.
- Search every chat at once, with filters for chat, sender, kind of message and date.
- Search text across the full stored history of the open chat.
- Send messages, files, photos, voice notes, polls, contacts and locations.
- Call one person at a time with audio.
- Post a text status to the contacts you pick.
- Keep the window available from the system tray.

## Install

Each [release](https://github.com/remcostoeten/kwebbol/releases) has a download for Linux, Windows and macOS. Sending voice notes, audio files, videos and GIFs, playing voice notes and testing the camera need [FFmpeg](https://ffmpeg.org) on your computer.

- **Arch Linux**: install `kwebbol-bin` from the AUR, for example with `yay -S kwebbol-bin`.
- **Other Linux** (64-bit Intel or AMD): unpack the `.tar.gz` into `~/.local`.
- **Windows** (64-bit): unpack the `.zip` and start `Kwebbol.exe`. Windows warns about an unknown publisher the first time. Choose **More info**, then **Run anyway**.
- **macOS 12 or newer** (Apple chip): open the `.dmg` and drag Kwebbol to **Applications**. The app is not signed by Apple. If macOS refuses to open it, go to **System Settings**, **Privacy & Security** and choose **Open Anyway**.

```bash
tar -xzf kwebbol-*-linux-x64.tar.gz --strip-components=1 -C ~/.local # Install on Linux
winget install ffmpeg # FFmpeg on Windows
brew install ffmpeg # FFmpeg on macOS
```

## Usage

On a Mac, use `Cmd` wherever this page says `Ctrl`.

Start Kwebbol. On the first launch, scan the pairing QR code from WhatsApp on your phone under **Linked devices**. If the camera cannot scan it, choose **Link with phone number** and type the code on your phone. Kwebbol syncs chats after linking.

Use the sidebar to select a chat or search for a contact. In a chat with a number that is not in your contacts, choose **Save contact** to give it a name. The contact also appears on your phone. When no text field has the focus, `Shift+1` to `Shift+9` open the first nine chats in the list. `Escape` moves the focus from the message field to the chat list, and back. When no text field has the focus, press `/` to search chats, contacts and messages by plain words in the sidebar. `Up` and `Down` move through the results, `Enter` opens one, and `Ctrl+Enter` opens it while the search stays focused. Press `Ctrl+F` to search the open chat. Press `Enter` or `Shift+Enter` to move between matches.

Press `Ctrl+K` for the command palette. Before you type, it shows your recent chats and searches and every command, such as muting the open chat, sending a poll or changing the theme. Type to find chats, commands, contacts and messages in one list. `Up` and `Down` move, `Enter` opens or runs, and `Escape` closes the palette.

The palette is also the advanced search. Plain words find chat names and messages that contain all of them, without minding capitals or accents. Put a phrase in quotes, put `-` in front of a word, filter or group to leave it out, and use `OR` and brackets for alternatives, as in `dinner (friday OR saturday)`. These filters narrow the messages, and the same filter twice means either one:

| Filter | Values |
| --- | --- |
| `in:` | Part of a chat name, or `group`, `private`, `archived`, `pinned`, `unread` |
| `from:` | Part of a name or phone number, or `me` |
| `to:` | A person you sent messages to |
| `has:` | `photo`, `video`, `voice`, `file`, `link`, `location`, `contact`, `poll`, `sticker`, `quote`, `reaction` |
| `file:` | Part of a file name or an extension, such as `file:pdf` |
| `before:` `after:` `on:` `during:` | A date such as `2026-03-14`, a month such as `2026-03` or `march`, a year, or `today`, `yesterday`, `this-week`, `last-week`, `this-month`, `last-month`, `this-year`, `last-year` |
| `at:` | A time of day, such as `at:9` or `at:22:00-06:00` |
| `is:` | `edited`, `deleted`, `unanswered`, `failed`, `starred` |
| `longer:` | Voice notes and videos longer than a length, such as `longer:2m` |
| `sort:` | `newest` (default) or `oldest` |

Put a value with spaces in quotes, as in `in:"Family chat"`. The line below the search field says in words what is searched, or what is wrong with the search. After you open a message, `Ctrl+K` brings the same search back. Only messages stored on this computer are searched.

You do not have to type filters in full. Press `Ctrl+K` again, or the button at the end of the field, for a list of all of them. After a filter such as `from:`, a list shows the values that fit. `Up` and `Down` move and `Tab` or `Enter` fills one in. A finished filter becomes a label. `Backspace`, `Left` and `Right` select it, a second `Backspace` removes it, and `-` switches between including and leaving out.

Press `Ctrl+S` to save a search under a name, and type that name to find it again. The empty palette shows your last searches. `Delete` or the cross removes one. Recent searches can be cleared and turned off in **Settings**.

Settings also shows your picture, name and about text, and changes them there and on your phone.

Open **Settings** with the gear at the top of the chat list, or with `Ctrl+,`, to enable 20% larger text or brighter secondary text. Accessibility switches can be reached with `Tab` and toggled with `Enter` or `Space`.

Press `Ctrl` and `+` or `-` to zoom the whole window, and `Ctrl+0` for the normal size. Drag the edge of the chat list to change its width. Below a certain width it shows only pictures. `Ctrl+Shift+B` does the same from the keyboard, and double-clicking the edge restores the normal width.

The **Plus** section in Settings has switches that are off by default. **Hide blue ticks** stops the blue ticks for messages and voice notes you read in private chats, while your phone still shows them as read. In groups, nothing is sent. **Hide online and last seen** keeps Kwebbol offline, so your last seen stays at the time you were last online on your phone. **Hide typing** stops showing others that you type. With **Keep deleted messages**, a message someone else deletes for everyone gets a **Show deleted message** button. Messages deleted before that switch was on cannot come back. **Keep disappearing messages** keeps a disappearing message on this computer after its timer ends. Your phone still removes it, and the sender is not told. A message kept this way stays when you turn the switch off.

Press `Ctrl+I` for the latest changes and a list of what Kwebbol covers compared with WhatsApp. The same page opens from **Settings**.

Choose and test your microphone under **Microphone and camera** in Settings. The choice applies to calls and voice notes. You can test your camera there too, but Kwebbol does not use it for anything else.

The **Theme** setting switches between the warm Sand palette and the dark Midnight palette. Run `kwebbol --version` to print the app version.

To call someone, open the chat and choose the phone button. Incoming calls appear at the top of the window, where you can answer, decline, mute or hang up. A video call can be answered with audio only. Group calls are not supported.

To keep a message at hand, move to it with the mouse or `Tab` and choose the star. Stars are private and sync with your phone. Type `is:starred` after `Ctrl+K` to find them. The pin next to it pins the message for everyone in the chat, for 24 hours, 7 days or 30 days. The last pinned message stays above the chat. Choose it to jump there.

Choose **Message info** on a message you sent to see who received and read it, and when. The times are kept for messages from this version on and for what your phone sends with its history.

Choose the sticker button next to the emoji button to send one of your recent or favourite stickers. They come from your phone when Kwebbol is linked and as you use them after that. `Left`, `Right`, `Up` and `Down` move, `Enter` sends and `F` adds or removes a favourite. A sticker in a chat has a button to send it again and a heart to save it as a favourite.

To send a voice note, choose the microphone next to the message field or press `Ctrl+Shift+R`. You can pause, listen back, continue, delete or send. `Escape` pauses the recording. A paused recording stays in its chat until you send it, delete it or quit Kwebbol.

To send files, choose **File** under the plus next to the message field, press `Ctrl+O`, drop them on the chat or paste them. They wait above the message field until you send. Text you type goes along with the first file. H.264 MP4 videos and GIFs play in the chat of the other person, which needs `ffmpeg` and `ffprobe`. Other videos are sent as files.

The plus also makes a poll and sends a contact or a location. `Up` and `Down` move through the menu and `Enter` chooses. A poll has 2 to 12 options, and `Enter` goes to the next field. A location is read from coordinates such as `52.37, 4.89`, a `geo:` link, or a Google Maps, Apple Maps or OpenStreetMap link that contains coordinates. Kwebbol does not go online for this, so open a short link in your browser first and paste the long one.

A link you type gets a preview with the title, description and picture of its page. It appears above the message field and goes along with the message. Only the first link gets one. Select the cross or press `Escape` to send the link without it, or turn off **Link previews** in Settings. If you send before the preview is ready, the message goes without it.

To add an emoji, type a smiley such as `:-)`, type `:` and part of its name, or press `Ctrl+E` to search all of them. `Tab` or `Enter` inserts the selected name. Smileys can be left as text under **Convert smileys** in Settings.

Choose the name at the top of a private chat for the contact info: picture, number, about text, the photos, videos, files and links shared in the chat, and the groups you are both in. Selecting a shared item shows its message. You can also mute, block or report from there.

Choose the name at the top of a group to see its picture, description, members and admins. There you can copy the invite link when you are allowed to, and leave the group. Selecting a group invite link in a message shows the group name and how many members it has, with a button to join.

The menu at the top right of a chat mutes it for 8 hours, a week or always, and changes the timer of disappearing messages. In some groups only admins can change that timer. In a private chat you can also block or report the person there. Kwebbol says what a report sends to WhatsApp before you confirm it. `Up` and `Down` move through the menu, and `Escape` goes back one step.

To post a status, choose the status button next to **New chat**, write the text and pick who can see it. Kwebbol does not show statuses from other people.

When close-to-tray is enabled, closing the window hides it in the tray. Choose **Quit** from the tray menu to exit. **Start minimized at login** starts Kwebbol in the tray when you log in. Opening it yourself always shows the window. If the same build is already running, its window is shown instead of starting a second one.

## Privacy

On Linux, Kwebbol stores its WhatsApp session and message database in `$XDG_DATA_HOME/kwebbol` or `~/.local/share/kwebbol`. Downloaded media is cached in `$XDG_CACHE_HOME/kwebbol/media` or `~/.cache/kwebbol/media`. On macOS these are `~/Library/Application Support/kwebbol` and `~/Library/Caches/kwebbol`, on Windows `%LOCALAPPDATA%\kwebbol`. Warnings, errors and the place of a crash are kept in `kwebbol.log` in the data folder, with long numbers hidden. On Linux and macOS, Kwebbol sets the app directories to mode `0700` and the database and cached media files to `0600`. The app connects to WhatsApp to link, sync, call and send messages. With **Link previews** on, which is the default, it also loads the page and picture of the first link you type, before you send the message. The owner of that website can see your IP address. Kwebbol sends no cookies and does not name itself or you. It skips addresses on your local network. Up to `0.1.0-alpha.7` the app was called Kwebbel. The first start under the new name moves the old `kwebbel` folders.

Both databases are encrypted with SQLCipher and cached media with XChaCha20-Poly1305. The key is created on first use and kept in the system keyring. On Linux, Kwebbol needs a running keyring such as GNOME Keyring or KWallet. Windows uses Credential Manager and macOS uses Keychain. Without that key the local messages cannot be read. Data from an older version is encrypted on the first start, after the older version has been closed. A file you open in another app is decrypted to a folder only you can read, in `$XDG_RUNTIME_DIR` or the cache folder, and removed when Kwebbol quits.

## Development

Kwebbol uses Rust edition 2024 and requires a Rust toolchain that supports it. Building also needs CMake and Perl, and on Linux the development files of ALSA and D-Bus. Voice notes need `ffmpeg` and `ffplay` at runtime, sending videos and GIFs needs `ffmpeg` and `ffprobe`, and the camera test needs `ffmpeg`.
Versions follow Semantic Versioning. Alpha releases use the `0.x.y-alpha.n` form; the Cargo package version is the source of truth. Each version has an entry in [CHANGELOG.md](CHANGELOG.md), which the app shows.

Pushing a tag such as `v0.1.0-alpha.8` builds Kwebbol for the three systems and publishes the release.

```bash
cargo run --release # Build and launch Kwebbol
cargo build --release # Build the optimized application
cargo build --profile dist # Build with link-time optimization, slower to compile
cargo test # Run the storage, encryption, settings and call audio tests
```

xxx,<br/>
[Remco Stoeten](https://remcostoeten.com)<br/>
<small>[MIT license](LICENSE)</small>

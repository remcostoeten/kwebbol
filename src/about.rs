const CHANGELOG: &str = include_str!("../CHANGELOG.md");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Coverage {
    Covered,
    Partly,
    Missing,
    Extra,
}

impl Coverage {
    pub const ALL: [Coverage; 4] = [Self::Covered, Self::Partly, Self::Missing, Self::Extra];

    /**
     * @name label
     * @description The name of this group of features in the app.
     *
     * @example
     * assert_eq!(Coverage::Partly.label(), "Partly");
     */
    pub fn label(self) -> &'static str {
        match self {
            Self::Covered => "Covered",
            Self::Partly => "Partly",
            Self::Missing => "Not yet",
            Self::Extra => "Extra",
        }
    }
}

pub struct Feature {
    pub coverage: Coverage,
    pub name: &'static str,
    pub note: &'static str,
}

const fn feature(coverage: Coverage, name: &'static str, note: &'static str) -> Feature {
    Feature { coverage, name, note }
}

pub const FEATURES: &[Feature] = &[
    feature(Coverage::Covered, "End-to-end encryption", "Kwebbol is a linked device, like WhatsApp Web."),
    feature(Coverage::Covered, "Link with a phone number", "Type a code on your phone when its camera cannot scan the QR code."),
    feature(Coverage::Covered, "Text messages and emoji", "Type a smiley or :name, or press Ctrl+E. Your unsent text is kept per chat on this computer, also after you quit."),
    feature(Coverage::Covered, "Bold, italic and other formatting", "Type *bold*, _italic_, ~strikethrough~ or `code`, or put ``` around a block of code."),
    feature(Coverage::Covered, "Mention people", "Type @ in a group and pick someone. Mentions of you are highlighted."),
    feature(Coverage::Covered, "Replies", "Select a quoted message to jump to it."),
    feature(Coverage::Covered, "Copy a message", "Copies the text or caption, with its line breaks and emoji."),
    feature(Coverage::Covered, "Reactions", "Pick one of six or any emoji from the picker. Choose it again to remove it."),
    feature(Coverage::Covered, "Forward a message", "Text, photos, videos, files and voice notes, to one or more chats at once."),
    feature(Coverage::Covered, "Edit and delete for everyone", "You can edit for 15 minutes after sending."),
    feature(Coverage::Covered, "Delete and clear chats", "From the chat menu, or delete one message only for you. Changes on your phone show up here too."),
    feature(Coverage::Covered, "Files", "Choose, drop or paste them, and see them before you send. MP3, M4A and other audio is sent as audio."),
    feature(Coverage::Covered, "Photos", "Send and view them, with or without a caption."),
    feature(Coverage::Covered, "Read receipts and typing", "Both ways, including online and last seen. Message info shows who received and read your message."),
    feature(Coverage::Covered, "Pin, archive and mark as unread", "Synced with your phone."),
    feature(Coverage::Covered, "Chat with a new number", "You don't have to save the contact first, and you can save it from the chat."),
    feature(Coverage::Covered, "Contact info", "Choose the name of a chat for the number, about text, shared media and groups in common, and to mute, block or report."),
    feature(Coverage::Covered, "Older messages", "Kwebbol asks your phone for them while you scroll up."),
    feature(Coverage::Covered, "Notifications", "With or without the message text. On Linux you can mark as read from them, and reply where your desktop supports it."),
    feature(Coverage::Covered, "Microphone choice", "Choose and test it in Settings, next to a camera test."),
    feature(Coverage::Covered, "Search", "Press / to search the chat list, or Ctrl+K for filters such as from:, in: and has:. Ctrl+F searches the open chat."),
    feature(Coverage::Covered, "Star and pin messages", "Find stars with is:starred in Ctrl+K. A pin lasts 24 hours, 7 days or 30 days."),
    feature(Coverage::Covered, "Zoom", "Ctrl and +, - or 0. Your choice is kept."),
    feature(Coverage::Partly, "Calls", "One person at a time with audio. No video or group calls."),
    feature(Coverage::Partly, "Status", "Post text to contacts you pick. You can't see other people's statuses."),
    feature(Coverage::Partly, "Groups", "Read and send messages, see the description, members and admins, copy the invite link and leave, and join one from an invite link. Renames, joins, leaves and admin changes show in the chat. You can't create or manage groups."),
    feature(Coverage::Covered, "Videos", "They play in the photo viewer with sound, and GIFs repeat without sound. You can still open them in your video player."),
    feature(Coverage::Covered, "Voice notes", "Pause, jump to any point and play at 1.5x or 2x. Pause and listen back before you send."),
    feature(Coverage::Partly, "Stickers", "Send recent and favourite ones, and save a received one with the heart. Animated ones show still, and you can't make your own."),
    feature(Coverage::Covered, "Contacts and locations", "Send one with the plus next to the message field. A location is sent by its coordinates or a map link. Message or save contacts you receive."),
    feature(Coverage::Partly, "Live location", "You see where it was shared and whether it is still live. Updates to the position are not supported yet, so follow it on your phone."),
    feature(Coverage::Covered, "Polls", "Make one with the plus next to the message field, vote and see the results."),
    feature(Coverage::Covered, "Disappearing messages", "They are removed when their timer ends, unless you keep them in Settings. Change the timer in the chat menu."),
    feature(Coverage::Partly, "View once", "You see that a photo or video arrived. Open it on your phone. It is never downloaded."),
    feature(Coverage::Covered, "Mute", "For 8 hours, a week or always, synced with your phone."),
    feature(Coverage::Covered, "Links", "Select a link or its preview to open it in your browser. The first link you send gets a preview, which you can remove before sending or turn off in Settings."),
    feature(Coverage::Missing, "Communities, channels and broadcast lists", ""),
    feature(Coverage::Covered, "Block and report", "In the menu of a private chat. Group and message reports stay on your phone."),
    feature(Coverage::Covered, "Edit your profile", "Change your picture, name and about text in Settings."),
    feature(Coverage::Missing, "More than one account", ""),
    feature(Coverage::Extra, "An app for Linux", "WhatsApp's own desktop apps are for Windows and Mac."),
    feature(Coverage::Extra, "Command palette", "Press Ctrl+K to open a chat, find a message or run a command."),
    feature(Coverage::Extra, "Your own shortcuts", "Change them in the settings file."),
    feature(Coverage::Extra, "Sand and Midnight themes", "They colour the whole app, not only the chat."),
    feature(Coverage::Extra, "System tray", "Jump to unread chats, control calls, check connection status, snooze notifications and toggle previews from the tray."),
];

/**
 * @name features
 * @description The features in one group, in the order they are shown.
 *
 * @example
 * let missing = features(Coverage::Missing).count();
 */
pub fn features(coverage: Coverage) -> impl Iterator<Item = &'static Feature> {
    FEATURES.iter().filter(move |feature| feature.coverage == coverage)
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Release {
    pub version: &'static str,
    pub date: &'static str,
    pub changes: Vec<&'static str>,
}

/**
 * @name releases
 * @description Reads the versions and their changes from CHANGELOG.md, newest first.
 *
 * @example
 * let latest = releases().first().map(|release| release.version);
 */
pub fn releases() -> Vec<Release> {
    let mut releases: Vec<Release> = Vec::new();
    for line in CHANGELOG.lines() {
        if let Some((version, date)) = line.strip_prefix("## ").and_then(|title| title.split_once(" - ")) {
            releases.push(Release {
                version,
                date,
                changes: Vec::new(),
            });
        } else if let (Some(change), Some(release)) = (line.strip_prefix("- "), releases.last_mut()) {
            release.changes.push(change);
        }
    }
    releases
}

use crate::palette::ColorTheme;
use crate::search::fold;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewChat,
    Search,
    Find,
    SendFile,
    SendPoll,
    SendContact,
    SendLocation,
    Emoji,
    Voice,
    Mute,
    Pin,
    Archive,
    MarkUnread,
    NewStatus,
    Settings,
    Theme,
    Sidebar,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    About,
    Hide,
    Quit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Situation {
    pub in_chat: bool,
    pub muted: bool,
    pub pinned: bool,
    pub archived: bool,
    pub collapsed: bool,
    pub theme: ColorTheme,
}

impl Command {
    pub const ALL: [Command; 23] = [
        Self::NewChat,
        Self::Find,
        Self::SendFile,
        Self::SendPoll,
        Self::SendContact,
        Self::SendLocation,
        Self::Emoji,
        Self::Voice,
        Self::Mute,
        Self::Pin,
        Self::Archive,
        Self::MarkUnread,
        Self::Settings,
        Self::Theme,
        Self::NewStatus,
        Self::Search,
        Self::Sidebar,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomReset,
        Self::About,
        Self::Hide,
        Self::Quit,
    ];

    /**
     * @name label
     * @description What the command does right now, so a muted chat offers to unmute.
     *
     * @example
     * assert_eq!(Command::Mute.label(&Situation::default()), "Mute this chat");
     */
    pub fn label(self, now: &Situation) -> &'static str {
        match self {
            Self::NewChat => "New chat",
            Self::Search => "Search the chat list",
            Self::Find => "Search in this chat",
            Self::SendFile => "Send a file",
            Self::SendPoll => "Send a poll",
            Self::SendContact => "Send a contact",
            Self::SendLocation => "Send a location",
            Self::Emoji => "Choose an emoji",
            Self::Voice => "Record a voice note",
            Self::Mute if now.muted => "Unmute this chat",
            Self::Mute => "Mute this chat",
            Self::Pin if now.pinned => "Unpin this chat",
            Self::Pin => "Pin this chat",
            Self::Archive if now.archived => "Unarchive this chat",
            Self::Archive => "Archive this chat",
            Self::MarkUnread => "Mark this chat as unread",
            Self::NewStatus => "New status",
            Self::Settings => "Settings",
            Self::Theme if now.theme == ColorTheme::Midnight => "Use the light theme",
            Self::Theme => "Use the dark theme",
            Self::Sidebar if now.collapsed => "Expand the chat list",
            Self::Sidebar => "Collapse the chat list",
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::ZoomReset => "Normal size",
            Self::About => "Changes and features",
            Self::Hide => "Close the window to the tray",
            Self::Quit => "Quit Kwebbol",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::NewChat => "compose",
            Self::Search | Self::Find => "search",
            Self::SendFile => "doc",
            Self::SendPoll => "poll",
            Self::SendContact => "contact",
            Self::SendLocation => "place",
            Self::Emoji => "emoji",
            Self::Voice => "mic",
            Self::Mute => "mute",
            Self::Pin => "pin",
            Self::Archive => "archive",
            Self::MarkUnread => "dot",
            Self::NewStatus => "status",
            Self::Settings | Self::Theme => "settings",
            Self::Sidebar => "back",
            Self::ZoomIn => "plus",
            Self::ZoomOut => "minus",
            Self::ZoomReset => "maximize",
            Self::About => "star",
            Self::Hide => "minimize",
            Self::Quit => "close",
        }
    }

    /**
     * @name shortcut
     * @description The name of the keyboard shortcut that does the same, when there is one.
     *
     * @example
     * assert_eq!(Command::NewChat.shortcut(), Some("new_chat"));
     */
    pub fn shortcut(self) -> Option<&'static str> {
        Some(match self {
            Self::NewChat => "new_chat",
            Self::Search => "search",
            Self::Find => "find",
            Self::SendFile => "attach",
            Self::Emoji => "emoji",
            Self::Voice => "voice",
            Self::Mute => "mute",
            Self::Pin => "pin",
            Self::Archive => "archive",
            Self::Settings => "settings",
            Self::Sidebar => "sidebar",
            Self::ZoomIn => "zoom_in",
            Self::ZoomOut => "zoom_out",
            Self::ZoomReset => "zoom_reset",
            Self::About => "about",
            Self::Hide => "hide",
            Self::Quit => "quit",
            Self::SendPoll
            | Self::SendContact
            | Self::SendLocation
            | Self::MarkUnread
            | Self::NewStatus
            | Self::Theme => {
                return None;
            }
        })
    }

    fn also(self) -> &'static str {
        match self {
            Self::NewChat => "message start",
            Self::Find => "find",
            Self::SendFile => "attach photo video document",
            Self::SendPoll => "vote",
            Self::SendLocation => "place map",
            Self::Emoji => "smiley",
            Self::Voice => "microphone audio",
            Self::Mute => "notifications silence",
            Self::Settings => "preferences options shortcuts",
            Self::Theme => "sand midnight color colour appearance",
            Self::Sidebar => "sidebar",
            Self::ZoomIn => "larger bigger",
            Self::ZoomOut => "smaller",
            Self::ZoomReset => "zoom reset 100",
            Self::About => "about version help",
            Self::Hide => "hide minimize",
            Self::Quit => "exit",
            _ => "",
        }
    }

    fn needs_chat(self) -> bool {
        matches!(
            self,
            Self::Find
                | Self::SendFile
                | Self::SendPoll
                | Self::SendContact
                | Self::SendLocation
                | Self::Emoji
                | Self::Voice
                | Self::Mute
                | Self::Pin
                | Self::Archive
                | Self::MarkUnread
        )
    }
}

/**
 * @name starts_word
 * @description Whether a word in the text starts with what was typed, ignoring capitals and accents.
 *
 * @example
 * assert!(starts_word("Family chat", "cha"));
 */
pub fn starts_word(text: &str, typed: &str) -> bool {
    let (text, typed) = (fold(text), fold(typed));
    text.match_indices(typed.trim()).any(|(at, _)| {
        text[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric())
    })
}

/**
 * @name find_commands
 * @description The commands that can run now and have a word starting with every typed word. Those whose label starts with the typed text come first.
 *
 * @example
 * assert_eq!(find_commands("quit", &Situation::default()), [Command::Quit]);
 */
pub fn find_commands(typed: &str, now: &Situation) -> Vec<Command> {
    let typed = fold(typed.trim());
    let mut found: Vec<Command> = Command::ALL
        .into_iter()
        .filter(|command| now.in_chat || !command.needs_chat())
        .filter(|command| {
            let text = format!("{} {}", command.label(now), command.also());
            typed
                .split_whitespace()
                .all(|word| starts_word(&text, word))
        })
        .collect();
    found.sort_by_key(|command| !fold(command.label(now)).starts_with(&typed));
    found
}

use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeDelta};
use gpui_kit::{Image, ImageFormat, SharedString};

pub type ChatId = SharedString;
pub type MessageId = u64;
pub type WireId = SharedString;
pub type Timestamp = NaiveDateTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tint {
    Sand,
    Sage,
    Rose,
    Clay,
    Mauve,
    Olive,
    Gray,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Delivery {
    Pending,
    Sent,
    Delivered,
    Read,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Unread,
    Groups,
    Archived,
}

#[derive(Default)]
pub struct HistorySync {
    running: Option<Option<u32>>,
    turn: u64,
}

impl HistorySync {
    /**
     * @name running
     * @description Whether history is still coming in, with the percentage when the phone sent one.
     *
     * @example
     * if sync.running().is_some() { println!("Syncing history"); }
     */
    pub fn running(&self) -> Option<Option<u32>> {
        self.running
    }

    /**
     * @name update
     * @description Records that a part of the history arrived and returns a turn to pass to give_up.
     *
     * @example
     * let turn = sync.update(Some(40));
     */
    pub fn update(&mut self, progress: Option<u32>) -> u64 {
        self.running = progress.is_none_or(|percent| percent < 100).then_some(progress);
        self.turn += 1;
        self.turn
    }

    /**
     * @name finish
     * @description Marks the history as complete.
     *
     * @example
     * sync.finish();
     */
    pub fn finish(&mut self) {
        self.running = None;
    }

    /**
     * @name give_up
     * @description Stops waiting for more history, unless another part arrived after the given turn.
     *
     * @example
     * sync.give_up(turn);
     */
    pub fn give_up(&mut self, turn: u64) {
        if self.turn == turn {
            self.finish();
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum CallPhase {
    Ringing { call_id: String, video: bool },
    Calling,
    Connecting,
    Connected(Instant),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Call {
    pub chat: ChatId,
    pub phase: CallPhase,
    pub muted: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum StatusPost {
    Draft,
    Sending,
    Posted(usize),
    Failed(SharedString),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Sender {
    Me,
    Contact(SharedString),
}

#[derive(Clone, Debug)]
pub struct LinkPreview {
    pub title: SharedString,
    pub description: SharedString,
    pub domain: SharedString,
    pub thumb: Option<Arc<Image>>,
}

#[derive(Clone, Debug)]
pub struct FileInfo {
    pub name: SharedString,
    pub meta: SharedString,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceNote {
    pub seconds: u32,
    pub waveform: Arc<[u8]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedContact {
    pub name: SharedString,
    pub number: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveLocation {
    pub lat: f64,
    pub lng: f64,
    pub until: Option<Timestamp>,
    pub stopped: bool,
}

impl LiveLocation {
    /**
     * @name status
     * @description Whether the location is still shared, and until when or that it ended. A share without a known end lasts 8 hours at most.
     *
     * @example
     * let line = location.status(message.sent_at, now());
     */
    pub fn status(&self, sent_at: Timestamp, now: Timestamp) -> String {
        let ends = self.until.unwrap_or(sent_at + TimeDelta::hours(8));
        if !self.stopped && now < ends {
            return match self.until {
                Some(until) => format!(
                    "Live until {}. Updates are not supported yet, follow it on your phone",
                    until.format("%H:%M")
                ),
                None => "Live. Updates are not supported yet, follow it on your phone".to_string(),
            };
        }
        match self.until {
            Some(until) if until <= now => format!("Sharing ended at {}", until.format("%H:%M")),
            _ => "Sharing ended".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Media {
    None,
    Photo,
    Video {
        seconds: u32,
        gif: bool,
    },
    Sticker,
    Voice(VoiceNote),
    File(FileInfo),
    Location {
        lat: f64,
        lng: f64,
    },
    LiveLocation(LiveLocation),
    Contact {
        name: SharedString,
        number: SharedString,
    },
    Contacts(Arc<[SharedContact]>),
    Poll(PollInfo),
    ViewOnce(SharedString),
    Unsupported,
    Notice(SharedString),
}

#[derive(Clone, Debug)]
pub struct PollOption {
    pub name: SharedString,
    pub votes: u32,
    pub mine: bool,
}

#[derive(Clone, Debug)]
pub struct PollInfo {
    pub question: SharedString,
    pub options: Vec<PollOption>,
    pub multiple: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub emoji: SharedString,
    pub count: u32,
    pub mine: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Transfer {
    Idle,
    Loading,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Attachment {
    pub width: u32,
    pub height: u32,
    pub thumb: Option<Arc<Image>>,
    pub path: Option<SharedString>,
    pub transfer: Transfer,
}

#[derive(Clone, Debug)]
pub struct Quote {
    pub target: Option<WireId>,
    pub sender: Sender,
    pub text: SharedString,
}

#[derive(Clone, Debug)]
pub struct Message {
    pub id: MessageId,
    pub wire_id: Option<WireId>,
    pub sender: Sender,
    pub sender_jid: Option<SharedString>,
    pub sent_at: Timestamp,
    pub text: SharedString,
    pub media: Media,
    pub link: Option<LinkPreview>,
    pub quote: Option<Quote>,
    pub delivery: Delivery,
    pub attachment: Option<Attachment>,
    pub edited: bool,
    pub revoked: bool,
    pub reactions: Vec<Reaction>,
    pub mentions: Vec<Mention>,
    pub starred: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    pub name: SharedString,
    pub me: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub jid: SharedString,
    pub name: SharedString,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMember {
    pub name: SharedString,
    pub number: SharedString,
    pub tint: Tint,
    pub admin: bool,
    pub me: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupDetails {
    pub description: SharedString,
    pub members: Vec<GroupMember>,
    pub invite_link: Option<SharedString>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInvite {
    pub name: SharedString,
    pub members: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommonGroup {
    pub jid: SharedString,
    pub name: SharedString,
}

impl GroupDetails {
    pub fn includes_me(&self) -> bool {
        self.members.iter().any(|member| member.me)
    }
}

impl Message {
    /**
     * @name can_forward
     * @description Whether a message can be forwarded: it was sent, is not deleted, and holds text, a photo, a video, a file or a voice note.
     *
     * @example
     * let forward = message.can_forward().then(|| forward_button(message.id));
     */
    pub fn can_forward(&self) -> bool {
        if self.wire_id.is_none() || self.revoked {
            return false;
        }
        match self.media {
            Media::None => !self.text.is_empty(),
            Media::Photo | Media::Video { .. } | Media::File(_) | Media::Voice(_) => true,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Chat {
    pub id: ChatId,
    pub name: SharedString,
    pub initials: SharedString,
    pub tint: Tint,
    pub group: bool,
    pub status: SharedString,
    pub pinned: bool,
    pub muted: bool,
    pub unread: u32,
    pub typing: bool,
    pub archived: bool,
    pub avatar: Option<SharedString>,
    pub presence: Option<SharedString>,
    pub preview: Option<Message>,
    pub messages: Vec<Message>,
    pub loaded: bool,
    pub timer: u32,
    pub muted_until: Option<i64>,
}

impl Chat {
    pub fn last(&self) -> Option<&Message> {
        match (self.messages.last(), self.preview.as_ref()) {
            (Some(loaded), Some(preview)) if preview.sent_at > loaded.sent_at => Some(preview),
            (loaded, preview) => loaded.or(preview),
        }
    }

    /**
     * @name without_messages
     * @description A copy to draw the chat with. Only its newest message comes along.
     *
     * @example
     * let shown = chat.without_messages();
     */
    pub fn without_messages(&self) -> Chat {
        Chat {
            id: self.id.clone(),
            name: self.name.clone(),
            initials: self.initials.clone(),
            status: self.status.clone(),
            avatar: self.avatar.clone(),
            presence: self.presence.clone(),
            preview: self.last().cloned(),
            messages: Vec::new(),
            ..*self
        }
    }

    pub fn last_at(&self) -> Option<Timestamp> {
        self.last().map(|message| message.sent_at)
    }

    pub fn first_name(&self) -> SharedString {
        self.name
            .split_whitespace()
            .next()
            .map(|part| SharedString::from(part.to_string()))
            .unwrap_or_else(|| self.name.clone())
    }
}

impl Sender {
    pub fn is_me(&self) -> bool {
        matches!(self, Sender::Me)
    }

    pub fn label(&self) -> SharedString {
        match self {
            Sender::Me => "You".into(),
            Sender::Contact(name) => name.clone(),
        }
    }
}

impl Delivery {
    pub fn code(self) -> i64 {
        match self {
            Delivery::Pending => 0,
            Delivery::Sent => 1,
            Delivery::Delivered => 2,
            Delivery::Read => 3,
            Delivery::Failed => 4,
        }
    }

    pub fn max_with(self, other: Delivery) -> Delivery {
        if self == Delivery::Failed || other.code() <= self.code() {
            self
        } else {
            other
        }
    }

    pub fn from_code(code: i64) -> Self {
        match code {
            1 => Delivery::Sent,
            2 => Delivery::Delivered,
            3 => Delivery::Read,
            4 => Delivery::Failed,
            _ => Delivery::Pending,
        }
    }
}

impl Media {
    /**
     * @name contacts
     * @description A contact card for one person, or a list for more.
     *
     * @example
     * let media = Media::contacts(people);
     */
    pub fn contacts(mut people: Vec<SharedContact>) -> Media {
        match people.pop() {
            Some(SharedContact { name, number }) if people.is_empty() => Media::Contact { name, number },
            last => {
                people.extend(last);
                Media::Contacts(people.into())
            }
        }
    }

    pub fn summary(&self) -> Option<SharedString> {
        match self {
            Media::None => None,
            Media::Photo => Some("Photo".into()),
            Media::Video { .. } => Some("Video".into()),
            Media::Sticker => Some("Sticker".into()),
            Media::Voice(note) => Some(format!("Voice note {}", duration(note.seconds)).into()),
            Media::File(file) => Some(file.name.clone()),
            Media::Location { .. } => Some("Location".into()),
            Media::LiveLocation(_) => Some("Live location".into()),
            Media::Contact { name, .. } => Some(format!("Contact: {name}").into()),
            Media::Contacts(people) => Some(format!("{} contacts", people.len()).into()),
            Media::Poll(poll) => Some(format!("Poll: {}", poll.question).into()),
            Media::ViewOnce(label) => Some(label.clone()),
            Media::Unsupported => Some("This message can be seen on your phone".into()),
            Media::Notice(line) => Some(line.clone()),
        }
    }

    pub fn icon(&self) -> Option<&'static str> {
        match self {
            Media::None | Media::Unsupported | Media::Notice(_) => None,
            Media::Photo | Media::Video { .. } | Media::Sticker | Media::ViewOnce(_) => Some("photo"),
            Media::Voice(_) => Some("mic"),
            Media::File(_) | Media::Contact { .. } | Media::Contacts(_) | Media::Poll(_) => Some("doc"),
            Media::Location { .. } | Media::LiveLocation(_) => Some("place"),
        }
    }
}

/**
 * @name duration
 * @description Formats a length in seconds as minutes and zero-padded seconds.
 *
 * @example
 * assert_eq!(duration(83), "1:23");
 */
pub fn duration(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/**
 * @name local_time
 * @description Converts unix seconds to local wall-clock time.
 *
 * @example
 * let sent_at = local_time(1_765_456_000);
 */
pub fn local_time(seconds: i64) -> Timestamp {
    DateTime::from_timestamp(seconds, 0)
        .map(|utc| utc.with_timezone(&Local).naive_local())
        .unwrap_or_default()
}

/**
 * @name unix_seconds
 * @description Converts local wall-clock time back to unix seconds.
 *
 * @example
 * let seconds = unix_seconds(message.sent_at);
 */
pub fn unix_seconds(at: Timestamp) -> i64 {
    at.and_local_timezone(Local)
        .earliest()
        .map(|local| local.timestamp())
        .unwrap_or_default()
}

/**
 * @name now
 * @description The current local time, truncated to whole seconds.
 *
 * @example
 * let sent_at = now();
 */
pub fn now() -> Timestamp {
    local_time(Local::now().timestamp())
}

/**
 * @name today
 * @description The current local date.
 *
 * @example
 * let is_today = message.sent_at.date() == today();
 */
pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

/**
 * @name initials
 * @description Up to two initials for an avatar, taken from the first letters of the name's words.
 *
 * @example
 * assert_eq!(initials("Lotte Bakker"), "LB");
 */
pub fn initials(name: &str) -> SharedString {
    let letters: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if letters.is_empty() {
        "#".into()
    } else {
        letters.into()
    }
}

/**
 * @name tint_for
 * @description A stable avatar tint for a chat id.
 *
 * @example
 * let tint = tint_for("31612345678@s.whatsapp.net");
 */
pub fn tint_for(id: &str) -> Tint {
    const TINTS: [Tint; 7] = [
        Tint::Sand,
        Tint::Sage,
        Tint::Rose,
        Tint::Clay,
        Tint::Mauve,
        Tint::Olive,
        Tint::Gray,
    ];
    let hash = id.bytes().fold(17u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    TINTS[(hash as usize) % TINTS.len()]
}

/**
 * @name phone_label
 * @description Readable fallback name for a WhatsApp id: a phone number with a plus sign, or the raw user part.
 *
 * @example
 * assert_eq!(phone_label("31612345678@s.whatsapp.net"), "+31612345678");
 */
pub fn phone_label(jid: &str) -> String {
    let user = jid.split('@').next().unwrap_or(jid);
    let user = user.split(':').next().unwrap_or(user);
    if jid.ends_with("@s.whatsapp.net") {
        format!("+{user}")
    } else {
        user.to_string()
    }
}

/**
 * @name timer_label
 * @description How long a disappearing message stays, in words.
 *
 * @example
 * assert_eq!(timer_label(604_800), "7 days");
 */
pub fn timer_label(seconds: u32) -> String {
    let (count, unit) = if seconds >= 86_400 && seconds % 86_400 == 0 && seconds != 86_400 {
        (seconds / 86_400, "day")
    } else if seconds >= 3_600 && seconds % 3_600 == 0 {
        (seconds / 3_600, "hour")
    } else {
        (seconds.div_ceil(60).max(1), "minute")
    };
    if count == 1 { format!("1 {unit}") } else { format!("{count} {unit}s") }
}

/**
 * @name thumbnail
 * @description Wraps the small JPEG preview WhatsApp embeds in media messages as a GPUI image.
 *
 * @example
 * let thumb = thumbnail(&bytes);
 */
pub fn thumbnail(bytes: &[u8]) -> Option<Arc<Image>> {
    (!bytes.is_empty()).then(|| Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes.to_vec())))
}

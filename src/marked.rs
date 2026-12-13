use gpui_kit::SharedString;
use rusqlite::{Connection, params};
use whatsapp_rust::wacore::proto_helpers::MessageExt;
use whatsapp_rust::waproto::whatsapp as wa;

use crate::db;
use crate::formatting::plain;
use crate::model::{Message, WireId};

const PINNED: i32 = 1;
const UNPINNED: i32 = 2;
const USUAL_PIN: u32 = 604_800;
const SHOWN_LENGTH: usize = 200;
const WRITE_PIN: &str = "INSERT INTO pins (chat, wire_id, pinned_at, ends) VALUES (?1, ?2, ?3, ?4)
     ON CONFLICT(chat, wire_id) DO UPDATE SET pinned_at = excluded.pinned_at, ends = excluded.ends";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PinFor {
    Day,
    Week,
    Month,
}

impl PinFor {
    pub const ALL: [PinFor; 3] = [Self::Day, Self::Week, Self::Month];

    /**
     * @name label
     * @description How long the pin stays, in words.
     *
     * @example
     * assert_eq!(PinFor::Week.label(), "7 days");
     */
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "24 hours",
            Self::Week => "7 days",
            Self::Month => "30 days",
        }
    }

    /**
     * @name seconds
     * @description How long the pin stays, in seconds.
     *
     * @example
     * assert_eq!(PinFor::Day.seconds(), 86_400);
     */
    pub fn seconds(self) -> u32 {
        match self {
            Self::Day => 86_400,
            Self::Week => 604_800,
            Self::Month => 2_592_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub wire_id: WireId,
    pub sender: SharedString,
    pub text: SharedString,
    pub ends: i64,
}

impl Pin {
    /**
     * @name of
     * @description A pin on a message, with its text on one line. Gives nothing for a deleted or unsent message.
     *
     * @example
     * let pin = Pin::of(&message, now + 86_400);
     */
    pub fn of(message: &Message, ends: i64) -> Option<Self> {
        let wire_id = message.wire_id.clone().filter(|_| !message.revoked)?;
        let text = if message.text.is_empty() {
            message.media.summary().unwrap_or_default()
        } else {
            let line = plain(&message.text)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            line.chars().take(SHOWN_LENGTH).collect::<String>().into()
        };
        Some(Self {
            wire_id,
            sender: message.sender.label(),
            text,
            ends,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinChange {
    pub target: String,
    pub at: i64,
    pub ends: i64,
}

impl PinChange {
    /**
     * @name new
     * @description A pin that was placed at a moment and lasts some seconds, where 0 seconds removes it.
     *
     * @example
     * let change = PinChange::new("ABC".into(), 1_000, 86_400);
     */
    pub fn new(target: String, at: i64, seconds: u32) -> Self {
        Self {
            target,
            at,
            ends: if seconds == 0 {
                0
            } else {
                at + i64::from(seconds)
            },
        }
    }
}

/**
 * @name set_star
 * @description Stars or unstars a message, also when the message itself has not arrived yet.
 *
 * @example
 * set_star(&db, "31612345678@s.whatsapp.net", "ABC", true)?;
 */
pub fn set_star(db: &Connection, chat: &str, wire_id: &str, starred: bool) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO stars (chat, wire_id, starred) VALUES (?1, ?2, ?3)
         ON CONFLICT(chat, wire_id) DO UPDATE SET starred = excluded.starred",
        params![chat, wire_id, starred],
    )?;
    Ok(())
}

/**
 * @name note_star
 * @description Stars a message from the history, unless a newer change of its star is already known.
 *
 * @example
 * note_star(&db, "31612345678@s.whatsapp.net", "ABC")?;
 */
pub fn note_star(db: &Connection, chat: &str, wire_id: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO stars (chat, wire_id, starred) VALUES (?1, ?2, 1)",
        params![chat, wire_id],
    )?;
    Ok(())
}

/**
 * @name save_pin
 * @description Saves a pin or an unpin that just happened.
 *
 * @example
 * save_pin(&db, "31612345678@s.whatsapp.net", &PinChange::new("ABC".into(), now, 86_400))?;
 */
pub fn save_pin(db: &Connection, chat: &str, change: &PinChange) -> rusqlite::Result<()> {
    db.execute(
        WRITE_PIN,
        params![chat, change.target, change.at, change.ends],
    )?;
    Ok(())
}

/**
 * @name note_pin
 * @description Saves a pin or an unpin from the history, unless a newer one of the same message is already known.
 *
 * @example
 * note_pin(&db, "31612345678@s.whatsapp.net", &change)?;
 */
pub fn note_pin(db: &Connection, chat: &str, change: &PinChange) -> rusqlite::Result<()> {
    db.execute(
        &format!("{WRITE_PIN} WHERE excluded.pinned_at > pins.pinned_at"),
        params![chat, change.target, change.at, change.ends],
    )?;
    Ok(())
}

/**
 * @name load_pins
 * @description The pinned messages of a chat whose time has not ended, the last pinned one first.
 *
 * @example
 * let pins = load_pins(&db, "31612345678@s.whatsapp.net", now)?;
 */
pub fn load_pins(db: &Connection, chat: &str, now: i64) -> rusqlite::Result<Vec<Pin>> {
    let pinned = db
        .prepare_cached(
            "SELECT wire_id, ends FROM pins WHERE chat = ?1 AND ends > ?2 ORDER BY pinned_at DESC, rowid DESC",
        )?
        .query_map(params![chat, now], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
    let ids: Vec<String> = pinned.iter().map(|(wire_id, _)| wire_id.clone()).collect();
    let messages = db::load_messages(db, chat, &ids)?;
    Ok(pinned
        .iter()
        .filter_map(|(wire_id, ends)| {
            let message = messages
                .iter()
                .find(|message| message.wire_id.as_deref() == Some(wire_id.as_str()))?;
            Pin::of(message, *ends)
        })
        .collect())
}

/**
 * @name forget
 * @description Removes the star and the pin of a message that is gone.
 *
 * @example
 * forget(&db, "31612345678@s.whatsapp.net", "ABC")?;
 */
pub fn forget(db: &Connection, chat: &str, wire_id: &str) -> rusqlite::Result<()> {
    for statement in [
        "DELETE FROM stars WHERE chat = ?1 AND wire_id = ?2",
        "DELETE FROM pins WHERE chat = ?1 AND wire_id = ?2",
    ] {
        db.prepare_cached(statement)?
            .execute(params![chat, wire_id])?;
    }
    Ok(())
}

/**
 * @name follow_alias
 * @description Moves the stars and pins of a chat to its phone number, for those that came in before the number was known.
 *
 * @example
 * follow_alias(&db, "123@lid", "31612345678@s.whatsapp.net")?;
 */
pub fn follow_alias(db: &Connection, lid: &str, pn: &str) -> rusqlite::Result<()> {
    for statement in [
        "UPDATE OR REPLACE stars SET chat = ?2 WHERE chat = ?1",
        "UPDATE OR REPLACE pins SET chat = ?2 WHERE chat = ?1",
    ] {
        db.prepare_cached(statement)?.execute(params![lid, pn])?;
    }
    Ok(())
}

/**
 * @name read_pin
 * @description The message that an incoming message pins and for how many seconds, where 0 removes the pin. Pass the length when it came separately.
 *
 * @example
 * if let Some((target, seconds)) = read_pin(&message, None) { println!("{target} for {seconds}"); }
 */
pub fn read_pin(message: &wa::Message, seconds: Option<u32>) -> Option<(String, u32)> {
    let base = message.get_base_message();
    let pin = base.pin_in_chat_message.as_option()?;
    let target = pin.key.as_option()?.id.clone()?;
    let length = |message: &wa::Message| {
        let context = message.message_context_info.as_option()?;
        context.message_add_on_duration_in_secs
    };
    let seconds = seconds.or_else(|| length(message)).or_else(|| length(base));
    Some((
        target,
        pin_length(pin.r#type.map(|kind| kind as i32), seconds)?,
    ))
}

fn pin_length(kind: Option<i32>, seconds: Option<u32>) -> Option<u32> {
    match kind {
        Some(PINNED) => Some(seconds.filter(|seconds| *seconds > 0).unwrap_or(USUAL_PIN)),
        Some(UNPINNED) => Some(0),
        _ => None,
    }
}

/**
 * @name pins_in_history
 * @description The pins and unpins that one message of the history carries, as a message of its own or attached to the pinned one.
 *
 * @example
 * for change in pins_in_history(&info) { note_pin(&db, chat, &change)?; }
 */
pub fn pins_in_history(info: &wa::WebMessageInfo) -> Vec<PinChange> {
    let sent = info.message_timestamp.map(|at| at as i64).unwrap_or(0);
    let moment =
        |server: Option<i64>, sender: Option<i64>| server.or(sender).map_or(sent, |ms| ms / 1000);
    let mut found = Vec::new();
    if let Some((target, seconds)) = info
        .message
        .as_option()
        .and_then(|message| read_pin(message, None))
    {
        found.push(PinChange::new(target, sent, seconds));
    }
    for addon in &info.message_add_ons {
        let length = addon
            .add_on_context_info
            .as_option()
            .and_then(|context| context.message_add_on_duration_in_secs);
        let pin = addon
            .message_add_on
            .as_option()
            .and_then(|message| read_pin(message, length));
        if let Some((target, seconds)) = pin {
            let at = moment(addon.server_timestamp_ms, addon.sender_timestamp_ms);
            found.push(PinChange::new(target, at, seconds));
        }
    }
    if let Some(pin) = info.pin_in_chat.as_option() {
        let length = pin
            .message_add_on_context_info
            .as_option()
            .and_then(|context| context.message_add_on_duration_in_secs);
        let target = pin
            .key
            .as_option()
            .and_then(|key| key.id.clone())
            .or_else(|| info.key.as_option().and_then(|key| key.id.clone()));
        if let (Some(target), Some(seconds)) = (
            target,
            pin_length(pin.r#type.map(|kind| kind as i32), length),
        ) {
            let at = moment(pin.server_timestamp_ms, pin.sender_timestamp_ms);
            found.push(PinChange::new(target, at, seconds));
        }
    }
    found
}

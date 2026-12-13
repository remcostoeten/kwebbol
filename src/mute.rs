use rusqlite::{Connection, params};

use crate::model::local_time;

const EIGHT_HOURS: i64 = 8 * 3_600;
const WEEK: i64 = 7 * 86_400;
const FIRST_MILLISECONDS: i64 = 100_000_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MuteFor {
    EightHours,
    Week,
    Always,
}

impl MuteFor {
    pub const ALL: [MuteFor; 3] = [Self::EightHours, Self::Week, Self::Always];

    /**
     * @name label
     * @description How long this mute lasts, in words.
     *
     * @example
     * assert_eq!(MuteFor::Week.label(), "1 week");
     */
    pub fn label(self) -> &'static str {
        match self {
            Self::EightHours => "8 hours",
            Self::Week => "1 week",
            Self::Always => "Always",
        }
    }

    /**
     * @name ends
     * @description When a mute that starts now is over, in unix seconds, or nothing when it stays.
     *
     * @example
     * assert_eq!(MuteFor::EightHours.ends(1_000), Some(29_800));
     */
    pub fn ends(self, now: i64) -> Option<i64> {
        match self {
            Self::EightHours => Some(now + EIGHT_HOURS),
            Self::Week => Some(now + WEEK),
            Self::Always => None,
        }
    }
}

/**
 * @name mute_end
 * @description Reads the end of a mute from WhatsApp, which sends seconds or milliseconds, as unix seconds. Nothing means it has no end.
 *
 * @example
 * assert_eq!(mute_end(1_800_000_000_000), Some(1_800_000_000));
 */
pub fn mute_end(stamp: i64) -> Option<i64> {
    match stamp {
        ..=0 => None,
        FIRST_MILLISECONDS.. => Some(stamp / 1_000),
        _ => Some(stamp),
    }
}

/**
 * @name is_muted
 * @description Whether a mute still counts at the given moment, in unix seconds.
 *
 * @example
 * assert!(!is_muted(true, Some(100), 100));
 */
pub fn is_muted(muted: bool, until: Option<i64>, now: i64) -> bool {
    muted && until.is_none_or(|until| until > now)
}

/**
 * @name until_label
 * @description When a mute ends, as short as the distance allows.
 *
 * @example
 * let label = until_label(now + 60, now);
 */
pub fn until_label(until: i64, now: i64) -> String {
    let (end, start) = (local_time(until), local_time(now));
    let time = end.format("%H:%M");
    match (end.date() - start.date()).num_days() {
        ..=0 => format!("Until {time}"),
        1 => format!("Until tomorrow {time}"),
        2..=6 => format!("Until {} {time}", end.format("%A")),
        7..=300 => format!("Until {}", end.format("%-d %b")),
        _ => format!("Until {}", end.format("%-d %b %Y")),
    }
}

/**
 * @name save_mute
 * @description Saves whether a chat is muted, and until when in unix seconds.
 *
 * @example
 * save_mute(&db, "31612345678@s.whatsapp.net", true, Some(1_800_000_000))?;
 */
pub fn save_mute(
    db: &Connection,
    jid: &str,
    muted: bool,
    until: Option<i64>,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE chats SET muted = ?2, muted_until = ?3 WHERE jid = ?1",
        params![jid, muted, until.unwrap_or(0)],
    )?;
    Ok(())
}

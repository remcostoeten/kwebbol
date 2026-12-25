use rusqlite::{Connection, params};

use crate::model::{Delivery, phone_label};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Recipient {
    pub jid: String,
    pub name: String,
    pub delivered_at: i64,
    pub read_at: i64,
}

#[derive(Default, PartialEq, Eq, Debug)]
pub struct Sorted {
    pub read: Vec<Recipient>,
    pub delivered: Vec<Recipient>,
    pub waiting: Vec<Recipient>,
}

/**
 * @name save_receipt
 * @description Stores when one person received and read one of your messages, in unix seconds where 0 is not yet. The first moment of each is kept.
 *
 * @example
 * save_receipt(&db, "1203@g.us", "3EB0", "31612345678@s.whatsapp.net", now, 0)?;
 */
pub fn save_receipt(
    db: &Connection,
    chat: &str,
    wire_id: &str,
    person: &str,
    delivered_at: i64,
    read_at: i64,
) -> rusqlite::Result<()> {
    db.prepare_cached(
        "INSERT INTO receipts (chat, wire_id, person, delivered_at, read_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(chat, wire_id, person) DO UPDATE SET
             delivered_at = CASE WHEN delivered_at = 0 THEN excluded.delivered_at ELSE delivered_at END,
             read_at = CASE WHEN read_at = 0 THEN excluded.read_at ELSE read_at END",
    )?
    .execute(params![chat, wire_id, person, delivered_at, read_at])?;
    Ok(())
}

/**
 * @name needs_audience
 * @description Whether a group message is yours and the people who should get it are not stored yet.
 *
 * @example
 * if needs_audience(&db, "1203@g.us", "3EB0")? { save_audience(&db, "1203@g.us", "3EB0", &members)?; }
 */
pub fn needs_audience(db: &Connection, chat: &str, wire_id: &str) -> rusqlite::Result<bool> {
    db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE chat = ?1 AND wire_id = ?2 AND from_me = 1)
         AND NOT EXISTS(SELECT 1 FROM receipts WHERE chat = ?1 AND wire_id = ?2 AND expected = 1)",
    )?
    .query_row(params![chat, wire_id], |row| row.get(0))
}

/**
 * @name save_audience
 * @description Stores who should get a group message, without you. Receipts that already came in are kept.
 *
 * @example
 * save_audience(&db, "1203@g.us", "3EB0", &["31612345678@s.whatsapp.net".to_string()])?;
 */
pub fn save_audience(
    db: &Connection,
    chat: &str,
    wire_id: &str,
    people: &[String],
) -> rusqlite::Result<()> {
    let mut insert = db.prepare_cached(
        "INSERT INTO receipts (chat, wire_id, person, expected) VALUES (?1, ?2, ?3, 1)
         ON CONFLICT(chat, wire_id, person) DO UPDATE SET expected = 1",
    )?;
    for person in people {
        insert.execute(params![chat, wire_id, person])?;
    }
    Ok(())
}

/**
 * @name read_by_everyone
 * @description Whether everyone who should get a group message has read it. False while the people are not known.
 *
 * @example
 * let blue = read_by_everyone(&db, "1203@g.us", "3EB0")?;
 */
pub fn read_by_everyone(db: &Connection, chat: &str, wire_id: &str) -> rusqlite::Result<bool> {
    db.prepare_cached(
        "SELECT COUNT(*) > 0 AND SUM(read_at = 0) = 0 FROM receipts
         WHERE chat = ?1 AND wire_id = ?2 AND expected = 1",
    )?
    .query_row(params![chat, wire_id], |row| row.get(0))
}

/**
 * @name follow_alias
 * @description Moves receipts stored under the private address of a person to their phone number.
 *
 * @example
 * follow_alias(&db, "123@lid", "31612345678@s.whatsapp.net")?;
 */
pub fn follow_alias(db: &Connection, lid: &str, pn: &str) -> rusqlite::Result<()> {
    db.prepare_cached(
        "INSERT INTO receipts (chat, wire_id, person, expected, delivered_at, read_at)
         SELECT chat, wire_id, ?2, expected, delivered_at, read_at FROM receipts WHERE person = ?1
         ON CONFLICT(chat, wire_id, person) DO UPDATE SET
             expected = MAX(expected, excluded.expected),
             delivered_at = CASE WHEN delivered_at = 0 THEN excluded.delivered_at ELSE delivered_at END,
             read_at = CASE WHEN read_at = 0 THEN excluded.read_at ELSE read_at END",
    )?
    .execute(params![lid, pn])?;
    db.prepare_cached("DELETE FROM receipts WHERE person = ?1")?
        .execute([lid])?;
    Ok(())
}

/**
 * @name recipients
 * @description The people who should get one of your messages or sent a receipt for it, by name.
 *
 * @example
 * let people = recipients(&db, "1203@g.us", "3EB0")?;
 */
pub fn recipients(db: &Connection, chat: &str, wire_id: &str) -> rusqlite::Result<Vec<Recipient>> {
    let mut statement = db.prepare_cached(
        "SELECT r.person, COALESCE(n.name, ''), r.delivered_at, r.read_at FROM receipts r
         LEFT JOIN names n ON n.jid = r.person
         WHERE r.chat = ?1 AND r.wire_id = ?2",
    )?;
    let rows = statement.query_map(params![chat, wire_id], |row| {
        let jid: String = row.get(0)?;
        let saved: String = row.get(1)?;
        Ok(Recipient {
            name: if saved.is_empty() {
                phone_label(&jid)
            } else {
                saved
            },
            jid,
            delivered_at: row.get(2)?,
            read_at: row.get(3)?,
        })
    })?;
    let mut people = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    people.sort_by_cached_key(|person| person.name.to_lowercase());
    Ok(people)
}

/**
 * @name sort_recipients
 * @description Splits the people of a message into who read it, who received it and who has not, in step with its ticks. Gives nothing for a group message from before receipts were kept.
 *
 * @example
 * let sorted = sort_recipients(people, Delivery::Delivered, true);
 */
pub fn sort_recipients(people: Vec<Recipient>, delivery: Delivery, group: bool) -> Option<Sorted> {
    let timed = people
        .iter()
        .any(|person| person.delivered_at > 0 || person.read_at > 0);
    if group && !timed && matches!(delivery, Delivery::Delivered | Delivery::Read) {
        return None;
    }
    let mut sorted = Sorted::default();
    for person in people {
        if person.read_at > 0 || delivery == Delivery::Read {
            sorted.read.push(person);
        } else if person.delivered_at > 0 || (!group && delivery == Delivery::Delivered) {
            sorted.delivered.push(person);
        } else {
            sorted.waiting.push(person);
        }
    }
    sorted.read.sort_by_key(|person| person.read_at);
    sorted.delivered.sort_by_key(|person| person.delivered_at);
    Some(sorted)
}

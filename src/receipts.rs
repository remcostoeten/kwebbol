use rusqlite::{Connection, params};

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

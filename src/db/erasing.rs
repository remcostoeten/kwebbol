use super::*;

/**
 * @name remove_expired
 * @description Deletes the messages whose disappearing timer ended, with their reactions, polls, stars and pins, and returns them so their files can go too.
 *
 * @example
 * let gone = remove_expired(&db, now)?;
 */
pub fn remove_expired(db: &Connection, now: i64) -> rusqlite::Result<Vec<Expired>> {
    let tx = db.unchecked_transaction()?;
    let mut expired = {
        let mut query = tx.prepare(
            "SELECT chat, wire_id, local_path FROM messages WHERE expires > 0 AND expires <= ?1",
        )?;
        let rows = query.query_map([now], |row| {
            Ok(Expired {
                chat: row.get(0)?,
                wire_id: row.get(1)?,
                file: row.get(2)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    erase_messages(
        &tx,
        &expired
            .iter()
            .map(|gone| (gone.chat.as_str(), gone.wire_id.as_str()))
            .collect::<Vec<_>>(),
    )?;
    let unused = unused_files(
        &tx,
        expired.iter().filter_map(|gone| gone.file.clone()).collect(),
    )?;
    for gone in &mut expired {
        gone.file = gone.file.take().filter(|file| unused.contains(file));
    }
    tx.commit()?;
    Ok(expired)
}

pub(super) fn erase_messages(db: &Connection, messages: &[(&str, &str)]) -> rusqlite::Result<()> {
    for statement in [
        "DELETE FROM reactions WHERE chat = ?1 AND target = ?2",
        "DELETE FROM poll_votes WHERE chat = ?1 AND poll_id = ?2",
        "DELETE FROM polls WHERE chat = ?1 AND wire_id = ?2",
        "DELETE FROM messages WHERE chat = ?1 AND wire_id = ?2",
        "DELETE FROM stars WHERE chat = ?1 AND wire_id = ?2",
        "DELETE FROM pins WHERE chat = ?1 AND wire_id = ?2",
        "DELETE FROM receipts WHERE chat = ?1 AND wire_id = ?2",
    ] {
        let mut delete = db.prepare(statement)?;
        for (chat, wire_id) in messages {
            delete.execute(params![chat, wire_id])?;
        }
    }
    Ok(())
}

pub(super) fn remove_messages(
    db: &Connection,
    chat: &str,
    select: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Removed> {
    let (wire_ids, files): (Vec<String>, Vec<Option<String>>) = db
        .prepare(select)?
        .query_map(params, |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .unzip();
    erase_messages(
        db,
        &wire_ids
            .iter()
            .map(|wire_id| (chat, wire_id.as_str()))
            .collect::<Vec<_>>(),
    )?;
    Ok(Removed {
        files: unused_files(db, files.into_iter().flatten().collect())?,
        wire_ids,
        gone: false,
    })
}

pub(super) fn unused_files(db: &Connection, files: Vec<String>) -> rusqlite::Result<Vec<String>> {
    if files.is_empty() {
        return Ok(files);
    }
    let used = db
        .prepare(
            "SELECT local_path FROM messages WHERE local_path IS NOT NULL
             UNION SELECT local_path FROM stickers WHERE local_path IS NOT NULL",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<HashSet<String>>>()?;
    Ok(files
        .into_iter()
        .filter(|file| !used.contains(file))
        .collect())
}

/**
 * @name removal_cutoff
 * @description The moment in unix seconds up to which the phone deleted or cleared a chat: the newest message it named, else when it did so, else everything.
 *
 * @example
 * assert_eq!(removal_cutoff(Some(100), None, Some(200)), 100);
 */
pub fn removal_cutoff(
    last_message: Option<i64>,
    last_system_message: Option<i64>,
    acted: Option<i64>,
) -> i64 {
    last_message
        .max(last_system_message)
        .filter(|seconds| *seconds > 0)
        .or(acted)
        .unwrap_or(i64::MAX)
}

/**
 * @name newest_row
 * @description The row of the message stored last. A removal asked for now leaves what is stored after it.
 *
 * @example
 * let seen = newest_row(&db)?;
 */
pub fn newest_row(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("SELECT IFNULL(MAX(rowid), 0) FROM messages", [], |row| row.get(0))
}

/**
 * @name delete_chat
 * @description Removes the messages of a deleted chat: those up to a moment in unix seconds, and those stored up to the row `seen`. The chat leaves the list, unless another message is left.
 *
 * @example
 * let removed = delete_chat(&db, "31612345678@s.whatsapp.net", now, 0)?;
 */
pub fn delete_chat(db: &Connection, chat: &str, until: i64, seen: i64) -> rusqlite::Result<Removed> {
    let tx = db.unchecked_transaction()?;
    let mut removed = remove_messages(
        &tx,
        chat,
        "SELECT wire_id, local_path FROM messages WHERE chat = ?1 AND (ts <= ?2 OR rowid <= ?3)",
        params![chat, until, seen],
    )?;
    let kept: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE chat = ?1)",
        [chat],
        |row| row.get(0),
    )?;
    removed.gone = !kept;
    if removed.gone {
        for statement in [
            "DELETE FROM reactions WHERE chat = ?1",
            "DELETE FROM poll_votes WHERE chat = ?1",
            "DELETE FROM polls WHERE chat = ?1",
            "DELETE FROM stars WHERE chat = ?1",
            "DELETE FROM pins WHERE chat = ?1",
            "DELETE FROM unsent_marks WHERE chat = ?1",
            "DELETE FROM receipts WHERE chat = ?1",
            "DELETE FROM drafts WHERE chat = ?1",
            "UPDATE chats SET last_ts = 0, unread = 0, pinned = 0, archived = 0, emptied = 0 WHERE jid = ?1",
        ] {
            tx.execute(statement, [chat])?;
        }
    }
    tx.commit()?;
    Ok(removed)
}

/**
 * @name clear_chat
 * @description Removes the messages of a chat up to a moment in unix seconds or a stored row and keeps the chat in the list. Starred messages stay, unless they are to be removed too.
 *
 * @example
 * let removed = clear_chat(&db, "31612345678@s.whatsapp.net", now, 0, false)?;
 */
pub fn clear_chat(
    db: &Connection,
    chat: &str,
    until: i64,
    seen: i64,
    delete_starred: bool,
) -> rusqlite::Result<Removed> {
    let tx = db.unchecked_transaction()?;
    let removed = remove_messages(
        &tx,
        chat,
        "SELECT wire_id, local_path FROM messages WHERE chat = ?1 AND (ts <= ?2 OR rowid <= ?3)
         AND (?4 OR wire_id NOT IN (SELECT wire_id FROM stars WHERE starred = 1))",
        params![chat, until, seen, delete_starred],
    )?;
    tx.execute(
        "UPDATE chats SET emptied = 1, unread = CASE WHEN EXISTS
             (SELECT 1 FROM messages WHERE chat = ?1 AND ts > ?2 AND rowid > ?3 AND from_me = 0) THEN unread ELSE 0 END
         WHERE jid = ?1",
        params![chat, until, seen],
    )?;
    tx.commit()?;
    Ok(removed)
}

/**
 * @name delete_message
 * @description Removes one message that was deleted for you only. The chat stays in the list, also when it was the last one.
 *
 * @example
 * let removed = delete_message(&db, "31612345678@s.whatsapp.net", "3EB0")?;
 */
pub fn delete_message(db: &Connection, chat: &str, wire_id: &str) -> rusqlite::Result<Removed> {
    let tx = db.unchecked_transaction()?;
    let removed = remove_messages(
        &tx,
        chat,
        "SELECT wire_id, local_path FROM messages WHERE chat = ?1 AND wire_id = ?2",
        params![chat, wire_id],
    )?;
    if !removed.wire_ids.is_empty() {
        tx.execute(
            "UPDATE chats SET emptied = 1,
                 unread = CASE WHEN EXISTS(SELECT 1 FROM messages WHERE chat = ?1) THEN unread ELSE 0 END
             WHERE jid = ?1",
            [chat],
        )?;
    }
    tx.commit()?;
    Ok(removed)
}

/**
 * @name keep_expired
 * @description Marks the messages whose disappearing timer ended as kept for good and returns how many. View once messages are left to be removed.
 *
 * @example
 * let kept = keep_expired(&db, now)?;
 */
pub fn keep_expired(db: &Connection, now: i64) -> rusqlite::Result<usize> {
    db.execute(
        "UPDATE messages SET expires = -1 WHERE expires > 0 AND expires <= ?1 AND media <> 'view_once'",
        [now],
    )
}

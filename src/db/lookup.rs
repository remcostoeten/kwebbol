use super::*;

/**
 * @name search_messages
 * @description Searches the full stored text history for one chat, in chronological order.
 *
 * @example
 * let matches = search_messages(&db, "31612345678@s.whatsapp.net", "meeting")?;
 */
pub fn search_messages(db: &Connection, jid: &str, query: &str) -> rusqlite::Result<Vec<String>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = db.prepare_cached(
        "SELECT wire_id FROM messages WHERE chat = ?1 AND instr(lower(text), lower(?2)) > 0
         ORDER BY ts, rowid",
    )?;
    let rows = statement.query_map(params![jid, query], |row| row.get(0))?;
    rows.collect()
}

pub(super) fn start_of_day(day: NaiveDate) -> i64 {
    unix_seconds(day.and_hms_opt(0, 0, 0).unwrap_or_default())
}

/**
 * @name index_messages
 * @description Adds waiting messages to the text index, the newest first, and returns how many it took. Fewer than asked for means that none are left.
 *
 * @example
 * while index_messages(&mut db, 500)? == 500 {}
 */
pub fn index_messages(db: &mut Connection, count: usize) -> rusqlite::Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let waiting: Vec<(i64, i64, String)> = tx
        .prepare_cached(
            "SELECT (m.ts << 30) | m.rowid, m.rowid, m.text FROM messages m
             WHERE m.rowid IN (SELECT message FROM search_queue ORDER BY message DESC LIMIT ?1) ORDER BY 1",
        )?
        .query_map([count as i64], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    {
        let mut add = tx.prepare_cached("INSERT OR REPLACE INTO message_search (rowid, text) VALUES (?1, ?2)")?;
        let mut done = tx.prepare_cached("DELETE FROM search_queue WHERE message = ?1")?;
        for (place, message, text) in &waiting {
            add.execute(params![place, fold(text)])?;
            done.execute([message])?;
        }
    }
    tx.commit()?;
    Ok(waiting.len())
}

pub(super) fn sources(filter: &Sql) -> &'static [Source] {
    if filter.words.is_some() {
        &[Source::Index, Source::WaitingNearby]
    } else {
        &[Source::Nearby]
    }
}

/**
 * @name search_all_messages
 * @description Finds the stored messages of every chat that match a parsed search, in the order it asks for, up to a limit. Dates in the search count from today. Give the last message of a page to get the next one.
 *
 * @example
 * let found = search_all_messages(&db, &search::parse("dinner in:family")?, today(), None, 50)?;
 */
pub fn search_all_messages(
    db: &Connection,
    query: &Query,
    today: NaiveDate,
    after: Option<&FoundMessage>,
    limit: usize,
) -> rusqlite::Result<Vec<FoundMessage>> {
    let Some(filter) = query.to_sql(today, start_of_day) else {
        return Ok(Vec::new());
    };
    let snapshot = db.unchecked_transaction()?;
    let mut found = Vec::new();
    for source in sources(&filter) {
        let mut part = search_source(&snapshot, *source, &filter, query.sort, after, limit)?;
        if *source != Source::Index && part.len() < limit {
            part = search_source(&snapshot, source.everything(), &filter, query.sort, after, limit)?;
        }
        found.extend(part);
    }
    match query.sort {
        Sort::Newest => found.sort_by_key(|found| std::cmp::Reverse(found.place())),
        Sort::Oldest => found.sort_by_key(FoundMessage::place),
    }
    found.truncate(limit);
    Ok(found)
}

pub(super) fn search_source(
    db: &Connection,
    source: Source,
    filter: &Sql,
    sort: Sort,
    after: Option<&FoundMessage>,
    limit: usize,
) -> rusqlite::Result<Vec<FoundMessage>> {
    let (order, beyond) = match sort {
        Sort::Newest => ("DESC", "<"),
        Sort::Oldest => ("ASC", ">"),
    };
    let (mut clause, mut params) = source.conditions(filter);
    let beyond = |row: &str| format!("({row}) {beyond} (?, ?)");
    let cursor = after.map(|after| [Value::Integer(after.ts), Value::Integer(after.row)]);
    if let Some(after) = after.filter(|_| source == Source::Index) {
        clause.push_str(&format!(" AND s.rowid {} ?", if sort == Sort::Newest { "<" } else { ">" }));
        params.push(Value::Integer((after.ts << 30) | after.row));
    }
    if let Some(cursor) = cursor.clone().filter(|_| source != Source::Index) {
        clause.push_str(&format!(" AND {}", beyond("m.ts, m.rowid")));
        params.extend(cursor);
    }
    if matches!(source, Source::Nearby | Source::WaitingNearby) {
        let start = cursor.as_ref().map(|_| format!("WHERE {}", beyond("ts, rowid"))).unwrap_or_default();
        clause.push_str(&format!(
            " AND m.rowid IN (SELECT rowid FROM messages {start} ORDER BY ts {order}, rowid {order} LIMIT {NEARBY})"
        ));
        params.extend(cursor.into_iter().flatten());
    }
    let sorting = if source == Source::Index {
        format!("s.rowid {order}")
    } else {
        format!("+m.ts {order}, m.rowid {order}")
    };
    params.push(Value::Integer(limit as i64));
    let mut statement = db.prepare(&format!(
        "SELECT m.chat, m.wire_id, m.sender, COALESCE(NULLIF(n.name, ''), NULLIF(m.sender_name, ''), ''),
                m.from_me, m.ts, m.text, m.rowid, m.media, m.media_meta
         FROM {} WHERE {clause} ORDER BY {sorting} LIMIT ?",
        source.tables()
    ))?;
    let rows = statement.query_map(params_from_iter(params), |row| {
        let sender_jid: String = row.get(2)?;
        let sender_name: String = row.get(3)?;
        let sender = if row.get::<_, bool>(4)? {
            Sender::Me
        } else if sender_name.is_empty() {
            Sender::Contact(phone_label(&sender_jid).into())
        } else {
            Sender::Contact(sender_name.into())
        };
        Ok(FoundMessage {
            chat: row.get(0)?,
            wire_id: row.get(1)?,
            sender,
            ts: row.get(5)?,
            text: row.get(6)?,
            row: row.get(7)?,
            media: media_from(&row.get::<_, String>(8)?, &row.get::<_, String>(9)?),
        })
    })?;
    rows.collect()
}

/**
 * @name count_messages
 * @description How many stored messages match a parsed search.
 *
 * @example
 * let total = count_messages(&db, &search::parse("dinner")?, today())?;
 */
pub fn count_messages(db: &Connection, query: &Query, today: NaiveDate) -> rusqlite::Result<usize> {
    let Some(filter) = query.to_sql(today, start_of_day) else {
        return Ok(0);
    };
    let snapshot = db.unchecked_transaction()?;
    let mut total = 0;
    for source in sources(&filter) {
        let (clause, params) = source.conditions(&filter);
        total += snapshot.query_row(
            &format!("SELECT COUNT(*) FROM {} WHERE {clause}", source.tables()),
            params_from_iter(params),
            |row| row.get::<_, i64>(0),
        )?;
    }
    Ok(total as usize)
}

/**
 * @name oldest_day
 * @description The day of the oldest message stored on this computer.
 *
 * @example
 * let day = oldest_day(&db)?;
 */
pub fn oldest_day(db: &Connection) -> rusqlite::Result<Option<NaiveDate>> {
    let oldest: Option<i64> = db.query_row("SELECT MIN(ts) FROM messages WHERE ts > 0", [], |row| row.get(0))?;
    Ok(oldest.map(|ts| local_time(ts).date()))
}

/**
 * @name load_searches
 * @description The recent and saved searches, the last used first.
 *
 * @example
 * let searches = load_searches(&db)?;
 */
pub fn load_searches(db: &Connection) -> rusqlite::Result<Vec<StoredSearch>> {
    db.prepare("SELECT text, name, used FROM searches ORDER BY used DESC, name")?
        .query_map([], |row| {
            Ok(StoredSearch {
                text: row.get(0)?,
                name: row.get(1)?,
                used: row.get(2)?,
            })
        })?
        .collect()
}

/**
 * @name store_searches
 * @description Replaces the recent and saved searches.
 *
 * @example
 * store_searches(&db, &searches)?;
 */
pub fn store_searches(db: &Connection, searches: &[StoredSearch]) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM searches", [])?;
    for search in searches {
        tx.execute(
            "INSERT OR REPLACE INTO searches (text, name, used) VALUES (?1, ?2, ?3)",
            params![search.text, search.name, search.used],
        )?;
    }
    tx.commit()
}

impl Source {
    pub(super) fn everything(self) -> Self {
        match self {
            Source::WaitingNearby => Source::Waiting,
            Source::Nearby => Source::All,
            other => other,
        }
    }

    pub(super) fn tables(self) -> String {
        let messages = match self {
            Source::Index => format!("message_search s CROSS JOIN messages m ON m.rowid = {SEARCH_ROW}"),
            _ => "messages m".to_string(),
        };
        format!(
            "{messages}
             CROSS JOIN chats c ON c.jid = m.chat AND c.last_ts > 0
             LEFT JOIN names n ON n.jid = m.sender
             LEFT JOIN names cn ON cn.jid = m.chat"
        )
    }

    pub(super) fn conditions(self, filter: &Sql) -> (String, Vec<Value>) {
        let mut params = Vec::new();
        let mut clause = String::new();
        match self {
            Source::Index => {
                clause.push_str("s.message_search MATCH ? AND ");
                params.push(Value::Text(filter.words.clone().unwrap_or_default()));
                for (bound, comparison) in [(filter.since, ">="), (filter.until, "<")] {
                    if let Some(seconds) = bound {
                        clause.push_str(&format!("s.rowid {comparison} ? AND "));
                        params.push(Value::Integer(seconds << 30));
                    }
                }
            }
            Source::Waiting | Source::WaitingNearby => {
                clause.push_str("m.rowid IN (SELECT message FROM search_queue) AND ");
            }
            Source::All | Source::Nearby => {}
        }
        clause.push_str(&format!("m.media <> 'notice' AND ({})", filter.clause));
        params.extend(filter.params.iter().cloned());
        (clause, params)
    }
}

use super::*;

pub(super) fn hydrate_messages(db: &Connection, chat: &str, messages: &mut [Message]) -> rusqlite::Result<()> {
    let me = meta(db, "me_jid").unwrap_or_default();
    attach_reactions(db, chat, &me, messages)?;
    attach_polls(db, chat, &me, messages)
}

pub(super) fn placeholders(count: usize) -> String {
    (2..=count + 1)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn attach_reactions(
    db: &Connection,
    chat: &str,
    me: &str,
    messages: &mut [Message],
) -> rusqlite::Result<()> {
    let targets: Vec<String> = messages
        .iter()
        .filter_map(|message| message.wire_id.as_ref().map(ToString::to_string))
        .collect();
    if targets.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "SELECT target, emoji, sender FROM reactions
         WHERE chat = ?1 AND emoji != '' AND target IN ({}) ORDER BY rowid",
        placeholders(targets.len())
    );
    let mut query = db.prepare(&sql)?;
    let rows = query.query_map(
        params_from_iter(std::iter::once(chat).chain(targets.iter().map(String::as_str))),
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let mut by_target: HashMap<String, Vec<Reaction>> = HashMap::new();
    for row in rows {
        let (target, emoji, sender) = row?;
        let list = by_target.entry(target).or_default();
        let mine = sender == me || sender == "me";
        match list.iter_mut().find(|r| r.emoji.as_ref() == emoji) {
            Some(reaction) => {
                reaction.count += 1;
                reaction.mine |= mine;
            }
            None => list.push(Reaction {
                emoji: emoji.into(),
                count: 1,
                mine,
            }),
        }
    }
    for message in messages.iter_mut() {
        if let Some(wire) = &message.wire_id
            && let Some(list) = by_target.remove(wire.as_ref())
        {
            message.reactions = list;
        }
    }
    Ok(())
}

pub(super) fn attach_polls(
    db: &Connection,
    chat: &str,
    me: &str,
    messages: &mut [Message],
) -> rusqlite::Result<()> {
    let ids: Vec<String> = messages
        .iter()
        .filter_map(|message| {
            matches!(&message.media, Media::Poll(_))
                .then(|| message.wire_id.as_ref().map(ToString::to_string))
                .flatten()
        })
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "SELECT wire_id, question, options, selectable FROM polls
         WHERE chat = ?1 AND wire_id IN ({})",
        placeholders(ids.len())
    );
    let mut query = db.prepare(&sql)?;
    let rows = query.query_map(
        params_from_iter(std::iter::once(chat).chain(ids.iter().map(String::as_str))),
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u32>(3)?,
            ))
        },
    )?;
    let polls: Vec<(String, String, String, u32)> = rows.collect::<rusqlite::Result<_>>()?;
    if polls.is_empty() {
        return Ok(());
    }
    let poll_ids: Vec<&str> = polls.iter().map(|(id, _, _, _)| id.as_str()).collect();
    let vote_sql = format!(
        "SELECT poll_id, voter, hashes FROM poll_votes
         WHERE chat = ?1 AND poll_id IN ({})",
        placeholders(poll_ids.len())
    );
    let mut vote_query = db.prepare(&vote_sql)?;
    let votes = vote_query.query_map(
        params_from_iter(std::iter::once(chat).chain(poll_ids.iter().copied())),
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        },
    )?;
    let mut votes_by_poll = HashMap::<String, Vec<(String, Vec<u8>)>>::new();
    for vote in votes {
        let (poll_id, voter, hashes) = vote?;
        votes_by_poll
            .entry(poll_id)
            .or_default()
            .push((voter, hashes));
    }
    let hydrated: HashMap<String, PollInfo> = polls
        .into_iter()
        .map(|(id, question, options, selectable)| {
            let names: Vec<&str> = options
                .split('\u{1f}')
                .filter(|option| !option.is_empty())
                .collect();
            let hashes: Vec<[u8; 32]> =
                names.iter().map(|name| compute_option_hash(name)).collect();
            let mut counts = vec![0u32; names.len()];
            let mut mine = vec![false; names.len()];
            for (voter, selected) in votes_by_poll.get(&id).into_iter().flatten() {
                for chosen in selected.chunks(32) {
                    if let Some(ix) = hashes.iter().position(|hash| hash.as_slice() == chosen) {
                        counts[ix] += 1;
                        if voter == me || voter == "me" {
                            mine[ix] = true;
                        }
                    }
                }
            }
            (
                id,
                PollInfo {
                    question: question.into(),
                    options: names
                        .iter()
                        .enumerate()
                        .map(|(ix, name)| PollOption {
                            name: name.to_string().into(),
                            votes: counts[ix],
                            mine: mine[ix],
                        })
                        .collect(),
                    multiple: selectable != 1,
                },
            )
        })
        .collect();
    for message in messages.iter_mut() {
        if let Some(wire_id) = message.wire_id.as_ref()
            && let Some(poll) = hydrated.get(wire_id.as_ref())
        {
            message.media = Media::Poll(poll.clone());
        }
    }
    Ok(())
}

pub fn save_reaction(
    db: &Connection,
    chat: &str,
    target: &str,
    sender: &str,
    emoji: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO reactions (chat, target, sender, emoji) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(chat, target, sender) DO UPDATE SET emoji = excluded.emoji",
        params![chat, target, sender, emoji],
    )?;
    Ok(())
}

pub fn save_poll(
    db: &Connection,
    chat: &str,
    wire_id: &str,
    poll: &StoredPoll,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO polls (chat, wire_id, question, options, selectable, secret, creator)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(chat, wire_id) DO UPDATE SET secret = COALESCE(polls.secret, excluded.secret)",
        params![
            chat,
            wire_id,
            poll.question,
            poll.options.join("\u{1f}"),
            poll.selectable,
            poll.secret,
            poll.creator
        ],
    )?;
    Ok(())
}

pub fn poll(db: &Connection, chat: &str, wire_id: &str) -> Option<StoredPoll> {
    db.query_row(
        "SELECT question, options, selectable, secret, creator FROM polls WHERE chat = ?1 AND wire_id = ?2",
        params![chat, wire_id],
        |row| {
            let options: String = row.get(1)?;
            Ok(StoredPoll {
                question: row.get(0)?,
                options: options.split('\u{1f}').filter(|o| !o.is_empty()).map(String::from).collect(),
                selectable: row.get(2)?,
                secret: row.get(3)?,
                creator: row.get(4)?,
            })
        },
    )
    .ok()
}

pub fn save_vote(
    db: &Connection,
    chat: &str,
    poll_id: &str,
    voter: &str,
    hashes: &[Vec<u8>],
) -> rusqlite::Result<()> {
    let joined: Vec<u8> = hashes.iter().flatten().copied().collect();
    db.execute(
        "INSERT INTO poll_votes (chat, poll_id, voter, hashes) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(chat, poll_id, voter) DO UPDATE SET hashes = excluded.hashes",
        params![chat, poll_id, voter, joined],
    )?;
    Ok(())
}

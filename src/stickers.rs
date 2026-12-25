use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rusqlite::{Connection, OptionalExtension, Row, params};

pub const RECENT_SHOWN: i64 = 40;
const FAVORITES_SHOWN: i64 = 200;
const COLUMNS: &str =
    "sha, direct_path, media_key, enc_sha, length, mime, width, height, favorite, local_path";

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct StickerFile {
    pub sha: Vec<u8>,
    pub direct_path: String,
    pub media_key: Vec<u8>,
    pub enc_sha: Option<Vec<u8>>,
    pub length: u64,
    pub mime: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Sticker {
    pub file: StickerFile,
    pub favorite: bool,
    pub path: Option<String>,
}

/**
 * @name save_sticker
 * @description Stores where a sticker can be fetched, and its cached file when there is one. What is already known is not blanked.
 *
 * @example
 * save_sticker(&db, &file, None)?;
 */
pub fn save_sticker(
    db: &Connection,
    file: &StickerFile,
    path: Option<&str>,
) -> rusqlite::Result<()> {
    db.prepare_cached(
        "INSERT INTO stickers (sha, direct_path, media_key, enc_sha, length, mime, width, height, local_path)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(sha) DO UPDATE SET
             direct_path = CASE WHEN excluded.direct_path <> '' THEN excluded.direct_path ELSE direct_path END,
             media_key = CASE WHEN excluded.direct_path <> '' THEN excluded.media_key ELSE media_key END,
             enc_sha = CASE WHEN excluded.direct_path <> '' THEN excluded.enc_sha ELSE enc_sha END,
             length = CASE WHEN excluded.length > 0 THEN excluded.length ELSE length END,
             mime = excluded.mime,
             width = MAX(width, excluded.width),
             height = MAX(height, excluded.height),
             local_path = COALESCE(excluded.local_path, local_path)",
    )?
    .execute(params![
        file.sha,
        file.direct_path,
        file.media_key,
        file.enc_sha,
        i64::try_from(file.length).unwrap_or(0),
        file.mime,
        file.width,
        file.height,
        path,
    ])?;
    Ok(())
}

/**
 * @name keep_message_sticker
 * @description Copies the sticker of a stored message into the sticker list and returns its hash.
 *
 * @example
 * let sha = keep_message_sticker(&db, "31612345678@s.whatsapp.net", "3EB0")?;
 */
pub fn keep_message_sticker(
    db: &Connection,
    chat: &str,
    wire_id: &str,
) -> rusqlite::Result<Option<Vec<u8>>> {
    let found = db
        .query_row(
            "SELECT dl_sha, dl_path, dl_key, dl_enc, COALESCE(dl_len, 0), COALESCE(mime, 'image/webp'),
                 width, height, local_path
             FROM messages
             WHERE chat = ?1 AND wire_id = ?2 AND media = 'sticker' AND dl_sha IS NOT NULL AND dl_path IS NOT NULL",
            params![chat, wire_id],
            |row| {
                let file = StickerFile {
                    sha: row.get(0)?,
                    direct_path: row.get(1)?,
                    media_key: row.get(2)?,
                    enc_sha: row.get(3)?,
                    length: row.get::<_, i64>(4)? as u64,
                    mime: row.get(5)?,
                    width: row.get(6)?,
                    height: row.get(7)?,
                };
                Ok((file, row.get::<_, Option<String>>(8)?))
            },
        )
        .optional()?;
    let Some((file, path)) = found else {
        return Ok(None);
    };
    save_sticker(db, &file, path.as_deref())?;
    Ok(Some(file.sha))
}

/**
 * @name mark_used
 * @description Puts a sticker among the recent ones, at a moment in unix milliseconds. An older moment changes nothing.
 *
 * @example
 * mark_used(&db, &sha, millis(sent_at))?;
 */
pub fn mark_used(db: &Connection, sha: &[u8], at: i64) -> rusqlite::Result<()> {
    db.prepare_cached("UPDATE stickers SET used_at = MAX(used_at, ?2) WHERE sha = ?1")?
        .execute(params![sha, at])?;
    Ok(())
}

/**
 * @name forget_recent
 * @description Takes a sticker out of the recent ones, unless it was used after the given moment.
 *
 * @example
 * forget_recent(&db, &sha, None)?;
 */
pub fn forget_recent(db: &Connection, sha: &[u8], last_sent: Option<i64>) -> rusqlite::Result<()> {
    db.prepare_cached(
        "UPDATE stickers SET used_at = 0 WHERE sha = ?1 AND (?2 IS NULL OR used_at <= ?2)",
    )?
    .execute(params![sha, last_sent])?;
    Ok(())
}

/**
 * @name set_favorite
 * @description Adds a sticker to the favourites or takes it out, at a moment in unix milliseconds.
 *
 * @example
 * set_favorite(&db, &sha, true, now)?;
 */
pub fn set_favorite(db: &Connection, sha: &[u8], favorite: bool, at: i64) -> rusqlite::Result<()> {
    db.prepare_cached("UPDATE stickers SET favorite = ?2, favorited_at = ?3 WHERE sha = ?1")?
        .execute(params![sha, favorite, at])?;
    Ok(())
}

/**
 * @name set_sticker_path
 * @description Remembers the cached file of a sticker.
 *
 * @example
 * set_sticker_path(&db, &sha, "/home/me/.cache/kwebbol/media/ab.webp")?;
 */
pub fn set_sticker_path(db: &Connection, sha: &[u8], path: &str) -> rusqlite::Result<()> {
    db.prepare_cached("UPDATE stickers SET local_path = ?2 WHERE sha = ?1")?
        .execute(params![sha, path])?;
    Ok(())
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Sticker> {
    Ok(Sticker {
        file: StickerFile {
            sha: row.get(0)?,
            direct_path: row.get(1)?,
            media_key: row.get(2)?,
            enc_sha: row.get(3)?,
            length: row.get::<_, i64>(4)? as u64,
            mime: row.get(5)?,
            width: row.get(6)?,
            height: row.get(7)?,
        },
        favorite: row.get(8)?,
        path: row.get(9)?,
    })
}

fn list(db: &Connection, filter: &str, limit: i64) -> rusqlite::Result<Vec<Sticker>> {
    let mut statement = db.prepare(&format!(
        "SELECT {COLUMNS} FROM stickers WHERE mime = 'image/webp' AND {filter} LIMIT ?1"
    ))?;
    let rows = statement.query_map([limit], from_row)?;
    rows.collect()
}

/**
 * @name sticker
 * @description One sticker by the hash of its file.
 *
 * @example
 * let found = sticker(&db, &sha)?;
 */
pub fn sticker(db: &Connection, sha: &[u8]) -> rusqlite::Result<Option<Sticker>> {
    db.query_row(
        &format!("SELECT {COLUMNS} FROM stickers WHERE sha = ?1"),
        [sha],
        from_row,
    )
    .optional()
}

/**
 * @name favorites
 * @description Your favourite stickers, the newest first.
 *
 * @example
 * let kept = favorites(&db)?;
 */
pub fn favorites(db: &Connection) -> rusqlite::Result<Vec<Sticker>> {
    list(
        db,
        "favorite = 1 ORDER BY favorited_at DESC",
        FAVORITES_SHOWN,
    )
}

/**
 * @name recents
 * @description The stickers that were used last, the newest first.
 *
 * @example
 * let used = recents(&db)?;
 */
pub fn recents(db: &Connection) -> rusqlite::Result<Vec<Sticker>> {
    list(db, "used_at > 0 ORDER BY used_at DESC", RECENT_SHOWN)
}

/**
 * @name millis
 * @description A moment in unix milliseconds, for the places where WhatsApp sends seconds.
 *
 * @example
 * assert_eq!(millis(1_700_000_000), 1_700_000_000_000);
 */
pub fn millis(at: i64) -> i64 {
    if at > 0 && at < 100_000_000_000 {
        at * 1000
    } else {
        at
    }
}

/**
 * @name filehash
 * @description The name WhatsApp gives a sticker when devices tell each other about it.
 *
 * @example
 * let index = filehash(&sha);
 */
pub fn filehash(sha: &[u8]) -> String {
    STANDARD.encode(sha)
}

/**
 * @name sha_of
 * @description The hash of the file behind such a name.
 *
 * @example
 * assert_eq!(sha_of(&filehash(b"abc")), Some(b"abc".to_vec()));
 */
pub fn sha_of(filehash: &str) -> Option<Vec<u8>> {
    STANDARD.decode(filehash).ok().filter(|sha| !sha.is_empty())
}

/**
 * @name file_stem
 * @description The name without extension under which a downloaded file is cached.
 *
 * @example
 * assert_eq!(file_stem(&[1, 171]), "01ab");
 */
pub fn file_stem(sha: &[u8]) -> String {
    sha.iter()
        .take(10)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/**
 * @name is_webp
 * @description Whether a file is the kind of picture a sticker is sent as.
 *
 * @example
 * assert!(!is_webp(b"GIF89a"));
 */
pub fn is_webp(data: &[u8]) -> bool {
    data.starts_with(b"RIFF") && data.get(8..12) == Some(&b"WEBP"[..])
}

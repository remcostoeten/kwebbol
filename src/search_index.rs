use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use async_channel::{Receiver, Sender, bounded};
use rusqlite::Connection;

use crate::db;

const SETTLE: Duration = Duration::from_millis(400);
const BETWEEN_PARTS: Duration = Duration::from_millis(15);
const PART: usize = 500;

static WAITING: OnceLock<Sender<()>> = OnceLock::new();

/**
 * @name start
 * @description Adds stored messages to the text index on a background thread, now and after every change. Does nothing when it already runs.
 *
 * @example
 * start(&database_path);
 */
pub fn start(path: &Path) {
    let (sender, changes) = bounded(1);
    if WAITING.set(sender).is_err() {
        return;
    }
    wake();
    let path = path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("search-index".into())
        .spawn(move || follow(&path, &changes));
    if let Err(error) = spawned {
        log::error!("could not start indexing messages for the search: {error}");
    }
}

/**
 * @name wake
 * @description Says that messages were stored or changed, so that the index catches up.
 *
 * @example
 * wake();
 */
pub fn wake() {
    if let Some(waiting) = WAITING.get() {
        waiting.try_send(()).ok();
    }
}

fn follow(path: &Path, changes: &Receiver<()>) {
    while changes.recv_blocking().is_ok() {
        std::thread::sleep(SETTLE);
        if let Err(error) = open(path).and_then(|mut db| catch_up(&mut db)) {
            log::error!("could not index messages for the search: {error}");
        }
    }
}

fn open(path: &Path) -> Result<Connection, String> {
    let key = crate::security::data_key().map_err(|error| error.to_string())?;
    db::open_secure(path, &key).map_err(|error| error.to_string())
}

fn catch_up(db: &mut Connection) -> Result<(), String> {
    while db::index_messages(db, PART).map_err(|error| error.to_string())? == PART {
        std::thread::sleep(BETWEEN_PARTS);
    }
    Ok(())
}

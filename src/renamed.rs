use std::io;
use std::path::{Path, PathBuf};

const FORMER_FOLDER: &str = "kwebbel";
const MESSAGES: &str = "messages.db";
const RUNNING_SOCKET: &str = "running.sock";

/**
 * @name former
 * @description The folder that held the same files when the app was still called Kwebbel.
 *
 * @example
 * assert_eq!(former(Path::new("/home/me/.cache/kwebbol")), Path::new("/home/me/.cache/kwebbel"));
 */
pub fn former(folder: &Path) -> PathBuf {
    folder.with_file_name(FORMER_FOLDER)
}

pub(crate) fn cache_folder() -> PathBuf {
    let media = crate::wa::media_dir();
    media.parent().map(Path::to_path_buf).unwrap_or(media)
}

/**
 * @name move_settings
 * @description Takes over the settings from before the app was renamed, when there are none yet.
 *
 * @example
 * move_settings();
 */
pub(crate) fn move_settings() {
    let path = crate::settings::settings_path();
    let Some(folder) = path.parent() else {
        return;
    };
    if let Err(error) = move_folder(&former(folder), folder) {
        eprintln!("could not take over the settings: {error}");
    }
}

/**
 * @name move_messages
 * @description Takes over the chats, the WhatsApp session and the downloads from before the app was renamed.
 *
 * @example
 * move_messages()?;
 */
pub(crate) fn move_messages() -> Result<(), String> {
    let data = crate::db::data_dir();
    if !has_chats_to_move(&data) {
        return Ok(());
    }
    let key = crate::security::stored_key()?;
    move_app_folders(&data, &cache_folder(), key.as_ref())
        .map_err(|error| match error.kind() {
            io::ErrorKind::ResourceBusy => {
                "Kwebbel, the app under its old name, is still open. Quit it from the tray first.".to_string()
            }
            _ => format!("your chats from Kwebbel could not be moved: {error}"),
        })
}

/**
 * @name move_app_folders
 * @description Moves the former data and cache folders to the given ones. Changes nothing while another window uses the chats, or when there are chats under the new name already.
 *
 * @example
 * move_app_folders(&data_dir(), &cache_folder(), Some(&key))?;
 */
pub fn move_app_folders(data: &Path, cache: &Path, key: Option<&[u8; 32]>) -> io::Result<()> {
    if !has_chats_to_move(data) {
        return Ok(());
    }
    let former_data = former(data);
    let mut claimed = Vec::new();
    for name in [MESSAGES, "session.db"] {
        let path = former_data.join(name);
        if path.exists() && std::fs::metadata(&path)?.len() > 0 {
            claimed.push(crate::security::claim_database(&path, key)?);
        }
    }
    move_folder(&former(cache), cache)?;
    move_folder(&former_data, data)
}

fn has_chats_to_move(data: &Path) -> bool {
    former(data).join(MESSAGES).exists() && !data.join(MESSAGES).exists()
}

fn move_folder(from: &Path, to: &Path) -> io::Result<()> {
    if !from.exists() {
        return Ok(());
    }
    if !to.exists() {
        return std::fs::rename(from, to);
    }
    let mut names = std::fs::read_dir(from)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    // An interrupted move is picked up again for as long as the messages are still in the former folder.
    names.sort_by_key(|name| name == MESSAGES);
    for name in names {
        if name == RUNNING_SOCKET {
            std::fs::remove_file(from.join(&name))?;
        } else if !to.join(&name).exists() {
            std::fs::rename(from.join(&name), to.join(&name))?;
        }
    }
    std::fs::remove_dir(from).or_else(|error| match error.kind() {
        io::ErrorKind::DirectoryNotEmpty => Ok(()),
        _ => Err(error),
    })
}

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

pub const MINIMIZED: &str = "--minimized";

fn entry_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|config| config.join("autostart/kwebbel.desktop"))
}

/**
 * @name launched_at_login
 * @description Whether this process was started by the login entry, which opens Kwebbel in the tray.
 *
 * @example
 * if launched_at_login() { window.minimize_window(); }
 */
pub fn launched_at_login() -> bool {
    std::env::args_os().any(|argument| argument == MINIMIZED)
}

/**
 * @name entry
 * @description The desktop entry that starts the given program in the tray at login.
 *
 * @example
 * let text = entry("/usr/bin/kwebbel");
 */
pub fn entry(program: &str) -> String {
    let mut quoted = String::new();
    for letter in program.chars() {
        match letter {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => quoted.extend([r"\\", letter.encode_utf8(&mut [0; 4])]),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(letter),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=Kwebbel\nComment=Start Kwebbel in the tray at login\nExec=\"{quoted}\" {MINIMIZED}\nIcon=internet-chat\nTerminal=false\n"
    )
}

/**
 * @name sync
 * @description Adds the login entry for this program when enabled, and removes it otherwise.
 *
 * @example
 * sync(settings.start_minimized)?;
 */
pub fn sync(enabled: bool) -> Result<()> {
    let path = entry_path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no config folder"))?;
    let program = std::env::current_exe()?;
    let program = program.to_string_lossy();
    // Linux adds this suffix when the program was updated while running.
    sync_at(&path, program.trim_end_matches(" (deleted)"), enabled)
}

/**
 * @name sync_at
 * @description Adds or removes the login entry at the given path.
 *
 * @example
 * sync_at(Path::new("/tmp/autostart/kwebbel.desktop"), "/usr/bin/kwebbel", true)?;
 */
pub fn sync_at(path: &Path, program: &str, enabled: bool) -> Result<()> {
    if enabled {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        return std::fs::write(path, entry(program));
    }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

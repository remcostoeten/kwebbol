use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

pub const MINIMIZED: &str = "--minimized";

fn entry_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|config| config.join("autostart/kwebbol.desktop"))
}

/**
 * @name launched_at_login
 * @description Whether this process was started by the login entry, which opens Kwebbol in the tray.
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
 * let text = entry("/usr/bin/kwebbol");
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
        "[Desktop Entry]\nType=Application\nName=Kwebbol\nComment=Start Kwebbol in the tray at login\nExec=\"{quoted}\" {MINIMIZED}\nIcon=internet-chat\nTerminal=false\n"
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
 * @name replace_former_entry
 * @description Swaps the login entry from before the app was renamed for the current one.
 *
 * @example
 * replace_former_entry(settings.start_minimized);
 */
pub fn replace_former_entry(enabled: bool) {
    let Some(former) = entry_path().map(|path| path.with_file_name("kwebbel.desktop")) else {
        return;
    };
    if !former.exists() {
        return;
    }
    if let Err(error) = sync(enabled).and_then(|()| std::fs::remove_file(former)) {
        eprintln!("could not replace the login entry: {error}");
    }
}

/**
 * @name sync_at
 * @description Adds or removes the login entry at the given path.
 *
 * @example
 * sync_at(Path::new("/tmp/autostart/kwebbol.desktop"), "/usr/bin/kwebbol", true)?;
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

use std::io::{Error, ErrorKind, Result};
use std::path::Path;
#[cfg(not(target_os = "windows"))]
use std::path::PathBuf;

pub const MINIMIZED: &str = "--minimized";

#[cfg(target_os = "macos")]
fn entry_path() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(format!("Library/LaunchAgents/{}.plist", crate::APP_ID)))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn entry_path() -> Option<PathBuf> {
    let settings = crate::folders::config_folder();
    settings.parent().map(|config| config.join("autostart/kwebbol.desktop"))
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
 * @name launch_agent
 * @description The macOS login item that starts the given program in the tray.
 *
 * @example
 * let text = launch_agent("/Applications/Kwebbol.app/Contents/MacOS/kwebbol");
 */
pub fn launch_agent(program: &str) -> String {
    let program = program.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n\t<string>{}</string>\n\t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>{program}</string>\n\t\t<string>{MINIMIZED}</string>\n\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n</dict>\n</plist>\n",
        crate::APP_ID
    )
}

/**
 * @name sync
 * @description Starts this program at login when enabled, and stops doing so otherwise.
 *
 * @example
 * sync(settings.start_minimized)?;
 */
#[cfg(not(target_os = "windows"))]
pub fn sync(enabled: bool) -> Result<()> {
    let path = entry_path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no home folder"))?;
    let program = std::env::current_exe()?;
    let program = program.to_string_lossy();
    // Linux adds this suffix when the program was updated while running.
    let program = program.trim_end_matches(" (deleted)");
    let text = if cfg!(target_os = "macos") { launch_agent(program) } else { entry(program) };
    sync_at(&path, &text, enabled)
}

#[cfg(target_os = "windows")]
pub fn sync(enabled: bool) -> Result<()> {
    let programs = windows_registry::CURRENT_USER
        .create(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .map_err(Error::other)?;
    if enabled {
        let program = std::env::current_exe()?;
        return programs
            .set_string("Kwebbol", format!("\"{}\" {MINIMIZED}", program.display()))
            .map_err(Error::other);
    }
    match programs.get_string("Kwebbol") {
        Ok(_) => programs.remove_value("Kwebbol").map_err(Error::other),
        Err(_) => Ok(()),
    }
}

/**
 * @name replace_former_entry
 * @description Swaps the login entry from before the app was renamed for the current one.
 *
 * @example
 * replace_former_entry(settings.start_minimized);
 */
#[cfg(target_os = "linux")]
pub fn replace_former_entry(enabled: bool) {
    let Some(former) = entry_path().map(|path| path.with_file_name("kwebbel.desktop")) else {
        return;
    };
    if !former.exists() {
        return;
    }
    if let Err(error) = sync(enabled).and_then(|()| std::fs::remove_file(former)) {
        log::error!("could not replace the login entry: {error}");
    }
}

/**
 * @name sync_at
 * @description Writes the login entry to the given path, or removes it.
 *
 * @example
 * sync_at(Path::new("/tmp/autostart/kwebbol.desktop"), &entry("/usr/bin/kwebbol"), true)?;
 */
pub fn sync_at(path: &Path, entry: &str, enabled: bool) -> Result<()> {
    if enabled {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        return std::fs::write(path, entry);
    }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

use std::process::{Command, Stdio};

#[cfg(target_os = "macos")]
const PACKAGE_FOLDERS: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"];

/**
 * @name program
 * @description Prepares another program, such as ffmpeg. On a Mac it is also found where package managers install it, and on Windows no console window appears.
 *
 * @example
 * let output = program("ffmpeg").arg("-version").output()?;
 */
pub fn program(name: &str) -> Command {
    #[cfg(target_os = "macos")]
    {
        // Apps started from the Finder do not get the PATH of the shell.
        let installed = PACKAGE_FOLDERS.iter().map(|folder| std::path::Path::new(folder).join(name)).find(|path| path.exists());
        Command::new(installed.unwrap_or_else(|| name.into()))
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = Command::new(name);
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Command::new(name)
}

/**
 * @name open_externally
 * @description Opens a file or a web address with the default app of this system.
 *
 * @example
 * open_externally("https://example.com")?;
 */
pub fn open_externally(target: impl AsRef<std::ffi::OsStr>) -> Result<(), String> {
    let (name, options): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(target_os = "windows") {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    program(name)
        .args(options)
        .arg(target)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start {name}: {error}"))
}

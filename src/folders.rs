use std::path::PathBuf;

struct Place {
    variable: &'static str,
    in_home: &'static str,
    folder: &'static str,
}

#[cfg(target_os = "windows")]
const CONFIG: Place = Place { variable: "APPDATA", in_home: "AppData/Roaming", folder: "kwebbol" };
#[cfg(target_os = "windows")]
const DATA: Place = Place { variable: "LOCALAPPDATA", in_home: "AppData/Local", folder: "kwebbol" };
#[cfg(target_os = "windows")]
const CACHE: Place = Place { variable: "LOCALAPPDATA", in_home: "AppData/Local", folder: "kwebbol/cache" };

#[cfg(target_os = "macos")]
const CONFIG: Place = Place { variable: "XDG_CONFIG_HOME", in_home: "Library/Application Support", folder: "kwebbol" };
#[cfg(target_os = "macos")]
const DATA: Place = Place { variable: "XDG_DATA_HOME", in_home: "Library/Application Support", folder: "kwebbol" };
#[cfg(target_os = "macos")]
const CACHE: Place = Place { variable: "XDG_CACHE_HOME", in_home: "Library/Caches", folder: "kwebbol" };

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const CONFIG: Place = Place { variable: "XDG_CONFIG_HOME", in_home: ".config", folder: "kwebbol" };
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const DATA: Place = Place { variable: "XDG_DATA_HOME", in_home: ".local/share", folder: "kwebbol" };
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const CACHE: Place = Place { variable: "XDG_CACHE_HOME", in_home: ".cache", folder: "kwebbol" };

const DOWNLOADS: Place = Place { variable: "XDG_DOWNLOAD_DIR", in_home: "Downloads", folder: "" };

impl Place {
    fn path(&self) -> PathBuf {
        std::env::var_os(self.variable)
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(self.in_home)))
            .unwrap_or_else(|| PathBuf::from("."))
            .join(self.folder)
    }
}

/**
 * @name config_folder
 * @description Where the settings live, in the place this system uses for them.
 *
 * @example
 * let path = config_folder().join("settings.json");
 */
pub fn config_folder() -> PathBuf {
    CONFIG.path()
}

/**
 * @name data_folder
 * @description Where the messages and the WhatsApp session live, in the place this system uses for app data.
 *
 * @example
 * let path = data_folder().join("messages.db");
 */
pub fn data_folder() -> PathBuf {
    DATA.path()
}

/**
 * @name cache_folder
 * @description Where downloaded media lives, in the place this system uses for files that can be fetched again.
 *
 * @example
 * let path = cache_folder().join("media");
 */
pub fn cache_folder() -> PathBuf {
    CACHE.path()
}

/**
 * @name opened_folder
 * @description Where decrypted copies wait while another app shows them: the private runtime folder of this user, or the cache folder where the system has none.
 *
 * @example
 * let path = opened_folder().join("scan.pdf");
 */
pub fn opened_folder() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|runtime| runtime.is_absolute())
        .map(|runtime| runtime.join("kwebbol/open"))
        .unwrap_or_else(|| cache_folder().join("open"))
}

/**
 * @name downloads_folder
 * @description Where files the user saves end up.
 *
 * @example
 * let path = downloads_folder().join("scan.pdf");
 */
pub fn downloads_folder() -> PathBuf {
    DOWNLOADS.path()
}

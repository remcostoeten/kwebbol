use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{Image, ImageFormat, SharedString};

use crate::wa;

const PROGRAM_EXTENSIONS: [&str; 34] = [
    "app", "appref-ms", "bat", "chm", "cmd", "com", "command", "cpl", "exe", "hta", "jar", "js", "jse", "lnk", "msc",
    "msi", "msix", "msp", "pif", "pkg", "ps1", "reg", "scf", "scr", "scpt", "terminal", "tool", "url", "vbe", "vbs",
    "workflow", "wsf", "wsh", "webloc",
];

#[derive(Clone, Debug)]
pub struct PendingFile {
    pub path: PathBuf,
    pub name: SharedString,
    pub size: SharedString,
    pub thumb: Option<Arc<Image>>,
    pasted: bool,
}

impl PendingFile {
    /**
     * @name inspect
     * @description Reads what is shown about a file before it is sent. Folders and unreadable files are refused.
     *
     * @example
     * let file = PendingFile::inspect(Path::new("/home/me/photo.jpg"), &key)?;
     */
    pub fn inspect(path: &Path, key: &[u8; 32]) -> Result<Self, String> {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        let details = std::fs::metadata(path).map_err(|error| format!("Could not read {name}: {error}"))?;
        if !details.is_file() {
            return Err(format!("{name} is a folder. Only files can be sent"));
        }
        let thumb = is_photo(path)
            .then(|| crate::security::read_media_file(path, key).ok())
            .flatten()
            .and_then(|data| wa::photo_preview(&data))
            .and_then(|(thumb, _, _)| crate::model::thumbnail(&thumb));
        Ok(Self {
            path: path.to_path_buf(),
            name: name.into(),
            size: wa::size_label(Some(details.len())).into(),
            thumb,
            pasted: false,
        })
    }

    /**
     * @name from_clipboard
     * @description Keeps a pasted image as an encrypted file in the given folder, so it can be sent like any other file.
     *
     * @example
     * let file = PendingFile::from_clipboard(&image, &media_dir(), &key)?;
     */
    pub fn from_clipboard(image: &Image, folder: &Path, key: &[u8; 32]) -> Result<Self, String> {
        let extension = extension(image.format).ok_or("This kind of image cannot be pasted")?;
        let stamp = chrono::Local::now().timestamp_micros();
        let path = folder.join(format!("pasted-{stamp}.{extension}"));
        crate::security::write_media_file(&path, &image.bytes, key)
            .map_err(|error| format!("Could not paste the image: {error}"))?;
        let file = Self::inspect(&path, key)?;
        Ok(Self {
            name: "Pasted image".into(),
            size: wa::size_label(Some(image.bytes.len() as u64)).into(),
            pasted: true,
            ..file
        })
    }

    /**
     * @name discard
     * @description Forgets a file that will not be sent. A pasted image is deleted, a chosen file is left alone.
     *
     * @example
     * file.discard();
     */
    pub fn discard(self) {
        if self.pasted
            && let Err(error) = std::fs::remove_file(&self.path)
        {
            eprintln!("could not remove a pasted image: {error}");
        }
    }
}

/**
 * @name is_photo
 * @description Whether a file is sent as a photo instead of a document.
 *
 * @example
 * assert!(is_photo(Path::new("a.jpg")));
 */
pub fn is_photo(path: &Path) -> bool {
    matches!(wa::mime_for(path), "image/jpeg" | "image/png" | "image/webp")
}

/**
 * @name can_paste
 * @description Whether an image from the clipboard can be sent.
 *
 * @example
 * assert!(can_paste(ImageFormat::Png));
 */
pub fn can_paste(format: ImageFormat) -> bool {
    extension(format).is_some()
}

fn extension(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("png"),
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Webp => Some("webp"),
        ImageFormat::Gif => Some("gif"),
        _ => None,
    }
}

/**
 * @name safe_name
 * @description Makes a received file name usable on every system, without characters that could point to another folder.
 *
 * @example
 * assert_eq!(safe_name("../offer: final.pdf"), ".._offer_ final.pdf");
 */
pub fn safe_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|letter| if letter.is_control() || r#"/\:*?"<>|"#.contains(letter) { '_' } else { letter })
        .collect();
    safe.trim_end_matches(['.', ' ']).to_string()
}

/**
 * @name create_unused
 * @description Creates a private file in a folder without replacing one. A taken name gets a number, such as scan (1).pdf.
 *
 * @example
 * let (file, path) = create_unused(&downloads_folder(), OsStr::new("scan.pdf"))?;
 */
pub fn create_unused(folder: &Path, name: &OsStr) -> std::io::Result<(File, PathBuf)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let name = Path::new(name);
    let mut number = 0_u32;
    loop {
        let mut candidate = name.file_stem().unwrap_or_default().to_os_string();
        if number > 0 {
            candidate.push(format!(" ({number})"));
        }
        if let Some(extension) = name.extension() {
            candidate.push(".");
            candidate.push(extension);
        }
        let path = folder.join(candidate);
        match options.open(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            opened => return opened.map(|file| (file, path)),
        }
    }
}

/**
 * @name runs_code
 * @description Whether opening this file would start a program on Windows or macOS.
 *
 * @example
 * assert!(runs_code(Path::new("invoice.pdf.exe")));
 */
pub fn runs_code(path: &Path) -> bool {
    path.extension()
        .map(|extension| extension.to_string_lossy().trim_end_matches(['.', ' ']).to_lowercase())
        .is_some_and(|extension| PROGRAM_EXTENSIONS.contains(&extension.as_str()))
}

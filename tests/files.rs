use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::{Image, ImageFormat};
use kwebbol::files::{PendingFile, cached_name, can_paste, create_unused, is_photo, runs_code, safe_name};
use kwebbol::security::read_media_file;

static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);
const KEY: [u8; 32] = [7; 32];

struct TemporaryFolder(PathBuf);

impl TemporaryFolder {
    fn new() -> Self {
        let sequence = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("kwebbol-files-{}-{sequence}", std::process::id()));
        std::fs::create_dir_all(&root).expect("temporary folder is created");
        Self(root)
    }
}

impl Drop for TemporaryFolder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("temporary folder is removed");
    }
}

fn logo() -> Vec<u8> {
    include_bytes!("../assets/kwebbol.png").to_vec()
}

#[test]
fn photo_is_shown_with_a_thumbnail_and_document_without() {
    let folder = TemporaryFolder::new();
    let photo = folder.0.join("logo.PNG");
    let document = folder.0.join("notes.txt");
    std::fs::write(&photo, logo()).expect("photo is written");
    std::fs::write(&document, vec![b'a'; 3 * 1024]).expect("document is written");

    let photo = PendingFile::inspect(&photo, &KEY).expect("photo is accepted");
    assert_eq!(photo.name.to_string(), "logo.PNG");
    assert!(photo.thumb.is_some());
    let document = PendingFile::inspect(&document, &KEY).expect("document is accepted");
    assert_eq!(document.size.to_string(), "3 KB");
    assert!(document.thumb.is_none());
}

#[test]
fn folders_and_missing_files_are_refused() {
    let folder = TemporaryFolder::new();
    assert!(PendingFile::inspect(&folder.0, &KEY).expect_err("folder is refused").contains("folder"));
    assert!(PendingFile::inspect(&folder.0.join("missing.pdf"), &KEY).is_err());
}

#[test]
fn pasted_image_is_encrypted_and_deleted_when_discarded() {
    let folder = TemporaryFolder::new();
    let image = Image::from_bytes(ImageFormat::Png, logo());
    let file = PendingFile::from_clipboard(&image, &folder.0, &KEY).expect("image is pasted");
    let path = file.path.clone();

    assert!(is_photo(&path));
    assert!(file.thumb.is_some());
    assert_ne!(std::fs::read(&path).expect("file exists"), logo());
    assert_eq!(read_media_file(&path, &KEY).expect("file is readable"), logo());
    file.discard();
    assert!(!path.exists());
}

#[test]
fn chosen_file_is_kept_when_discarded() {
    let folder = TemporaryFolder::new();
    let path = folder.0.join("notes.txt");
    std::fs::write(&path, b"keep").expect("document is written");
    PendingFile::inspect(&path, &KEY).expect("document is accepted").discard();
    assert!(path.exists());
}

#[test]
fn only_image_formats_that_can_be_sent_are_pasted() {
    assert!(can_paste(ImageFormat::Png));
    assert!(can_paste(ImageFormat::Gif));
    assert!(!can_paste(ImageFormat::Svg));
}

#[test]
fn received_names_cannot_point_to_another_folder() {
    assert_eq!(safe_name("Offer 12: final?.pdf"), "Offer 12_ final_.pdf");
    assert_eq!(safe_name(r"..\..\Startup\tool.bat"), ".._.._Startup_tool.bat");
    assert_eq!(safe_name("notes.txt. "), "notes.txt");
    assert_eq!(safe_name("Zomer café 🌞.jpg"), "Zomer café 🌞.jpg");
}

#[test]
fn programs_are_told_apart_from_documents() {
    assert!(runs_code(Path::new("invoice.pdf.EXE")));
    assert!(runs_code(Path::new("setup.command")));
    assert!(!runs_code(Path::new("invoice.pdf")));
    assert!(!runs_code(Path::new("README")));
}

#[test]
fn a_taken_name_gets_a_number_instead_of_being_replaced() {
    let folder = TemporaryFolder::new();
    std::fs::write(folder.0.join("scan.pdf"), b"first").expect("file is written");
    let taken: Vec<_> = (0..2)
        .map(|_| create_unused(&folder.0, OsStr::new("scan.pdf")).expect("file is created").1)
        .collect();
    assert_eq!(taken, [folder.0.join("scan (1).pdf"), folder.0.join("scan (2).pdf")]);
    assert_eq!(std::fs::read(folder.0.join("scan.pdf")).expect("file is read"), b"first");
    let (_, bare) = create_unused(&folder.0, OsStr::new("notes")).expect("file is created");
    assert_eq!(bare, folder.0.join("notes"));
}

#[test]
fn downloads_keep_their_extension_or_take_one_from_the_type() {
    assert_eq!(cached_name("4f2a", Some("song.flac"), "audio/mpeg"), "4f2a-song.flac");
    assert_eq!(cached_name("4f2a", Some("report"), "application/pdf"), "4f2a-report.pdf");
    assert_eq!(cached_name("4f2a", Some("Dr. Smith notes"), "text/plain"), "4f2a-Dr. Smith notes.txt");
    assert_eq!(cached_name("4f2a", Some("setup"), "application/x-msdownload"), "4f2a-setup");
    assert_eq!(cached_name("4f2a", None, "audio/ogg; codecs=opus"), "4f2a.ogg");
    assert_eq!(cached_name("4f2a", None, "application/x-unknown"), "4f2a.bin");
}

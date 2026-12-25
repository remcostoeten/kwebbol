use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbol::audio::{is_audio, probe, read_length, shown};

static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);

struct TemporaryFolder(PathBuf);

impl TemporaryFolder {
    fn new() -> Self {
        let sequence = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("kwebbol-audio-{}-{sequence}", std::process::id()));
        std::fs::create_dir_all(&root).expect("temporary folder is created");
        Self(root)
    }

    fn sample(&self, name: &str) -> Vec<u8> {
        let path = self.0.join(name);
        let made = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-y",
            ])
            .arg(&path)
            .status()
            .expect("ffmpeg starts");
        assert!(made.success());
        std::fs::read(&path).expect("sample is readable")
    }
}

impl Drop for TemporaryFolder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("temporary folder is removed");
    }
}

#[test]
fn mp3_and_m4a_give_their_length() {
    let folder = TemporaryFolder::new();
    assert_eq!(probe(&folder.sample("song.mp3")), Ok(2));
    assert_eq!(probe(&folder.sample("song.m4a")), Ok(2));
}

#[test]
fn audio_that_whatsapp_cannot_play_is_refused() {
    let folder = TemporaryFolder::new();
    assert!(probe(&folder.sample("tone.wav")).is_err());
    assert!(probe(b"not audio").is_err());
}

#[test]
fn length_is_read_from_the_last_packet() {
    let json = br#"{"packets":[{"pts_time":"0.000000","duration_time":"0.500000"},{"pts_time":"64.800000","duration_time":"0.400000"}],"streams":[{"codec_name":"mp3"}]}"#;
    assert_eq!(read_length(json), Some(65));
    assert_eq!(read_length(br#"{"packets":[],"streams":[{"codec_name":"mp3"}]}"#), None);
    assert_eq!(
        read_length(br#"{"packets":[{"pts_time":"1.0"}],"streams":[{"codec_name":"vorbis"}]}"#),
        None
    );
}

#[test]
fn audio_is_recognised_by_its_name() {
    assert!(is_audio(Path::new("a.MP3")));
    assert!(is_audio(Path::new("a.m4a")));
    assert!(!is_audio(Path::new("a.mp4")));
    assert!(!is_audio(Path::new("a.pdf")));
}

#[test]
fn an_audio_file_shows_its_name_and_length() {
    let file = shown("song.mp3", 205);
    assert_eq!(
        (file.name.to_string(), file.meta.to_string()),
        ("song.mp3".to_string(), "Audio · 3:25".to_string())
    );
    assert_eq!(shown("Audio", 0).meta.to_string(), "Audio");
}

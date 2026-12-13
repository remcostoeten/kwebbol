use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbol::player::{Clip, Playback, frame_size, probe, read_clip, streamable};

static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);

struct TemporaryFolder(PathBuf);

impl TemporaryFolder {
    fn new() -> Self {
        let sequence = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("kwebbol-player-{}-{sequence}", std::process::id()));
        std::fs::create_dir_all(&root).expect("temporary folder is created");
        Self(root)
    }

    fn video(&self, flags: &[&str]) -> Vec<u8> {
        let path = self.0.join("sample.mp4");
        let made = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x120:rate=10:duration=2",
            ])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=2"])
            .args(["-pix_fmt", "yuv420p", "-c:a", "aac"])
            .args(flags)
            .arg("-y")
            .arg(&path)
            .status()
            .expect("ffmpeg starts");
        assert!(made.success());
        std::fs::read(&path).expect("sample is read")
    }
}

impl Drop for TemporaryFolder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn top_level(data: &[u8]) -> Vec<String> {
    let mut kinds = Vec::new();
    let mut at = 0;
    while at + 8 <= data.len() {
        let size = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        kinds.push(String::from_utf8_lossy(&data[at + 4..at + 8]).to_string());
        at += size.max(8);
    }
    kinds
}

#[test]
fn frames_fit_the_player_with_even_sides() {
    assert_eq!(frame_size(1920, 1080), (960, 540));
    assert_eq!(frame_size(1080, 1920), (540, 960));
    assert_eq!(frame_size(320, 240), (320, 240));
    assert_eq!(frame_size(81, 61), (80, 60));
    assert_eq!(frame_size(0, 0), (2, 2));
}

#[test]
fn clips_are_upright_and_know_their_sound() {
    let turned = br#"{"streams":[{"codec_type":"video","width":320,"height":240,"side_data_list":[{"rotation":-90}]},{"codec_type":"audio"}],"format":{"duration":"4.500000"}}"#;
    assert_eq!(
        read_clip(turned),
        Some(Clip {
            width: 240,
            height: 320,
            seconds: 4.5,
            sound: true,
        })
    );
    let gif = br#"{"streams":[{"codec_type":"video","width":160,"height":120}],"format":{}}"#;
    assert_eq!(
        read_clip(gif),
        Some(Clip {
            width: 160,
            height: 120,
            seconds: 0.,
            sound: false,
        })
    );
    assert_eq!(
        read_clip(br#"{"streams":[{"codec_type":"audio"}],"format":{}}"#),
        None
    );
    assert_eq!(read_clip(b"nonsense"), None);
}

#[test]
fn an_index_at_the_end_moves_to_the_front_and_still_plays() {
    let folder = TemporaryFolder::new();
    let original = folder.video(&[]);
    let kinds = top_level(&original);
    let moov = kinds
        .iter()
        .position(|kind| kind == "moov")
        .expect("sample has an index");
    let mdat = kinds
        .iter()
        .position(|kind| kind == "mdat")
        .expect("sample has media");
    assert!(moov > mdat, "ffmpeg writes the index last by default");

    let moved = streamable(&original).expect("the index moves");
    assert_eq!(moved.len(), original.len());
    let kinds = top_level(&moved);
    assert!(
        kinds.iter().position(|kind| kind == "moov") < kinds.iter().position(|kind| kind == "mdat")
    );
    assert_eq!(streamable(&moved), None);

    let data: Arc<[u8]> = moved.into();
    let clip = probe(data.clone()).expect("ffprobe reads the video from a pipe");
    assert_eq!((clip.width, clip.height), (160, 120));
    assert!(clip.sound);
    assert!((clip.seconds - 2.).abs() < 0.2);

    let playback = Playback::start(data, &clip, 0.5, true).expect("ffmpeg starts");
    assert_eq!((playback.width, playback.height), (160, 120));
    let frame = playback.frames.recv_blocking().expect("a picture arrives");
    assert_eq!(frame.len(), 160 * 120 * 4);
}

#[test]
fn files_that_already_stream_or_are_not_mp4_stay_as_they_are() {
    let folder = TemporaryFolder::new();
    let ready = folder.video(&["-movflags", "+faststart"]);
    assert_eq!(streamable(&ready), None);
    assert_eq!(streamable(b"GIF89a"), None);
    assert_eq!(streamable(&[]), None);
}

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use kwebbel::video::{Shape, is_video, prepare, read_shape};

static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);

struct TemporaryFolder(PathBuf);

impl TemporaryFolder {
    fn new() -> Self {
        let sequence = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("kwebbel-video-{}-{sequence}", std::process::id()));
        std::fs::create_dir_all(root.join("media")).expect("temporary folder is created");
        Self(root)
    }

    fn sample(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        let made = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=81x61:rate=5:duration=2"])
            .args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-y"])
            .arg(&path)
            .status()
            .expect("ffmpeg starts");
        assert!(made.success());
        path
    }

    fn media(&self) -> PathBuf {
        self.0.join("media")
    }
}

impl Drop for TemporaryFolder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("temporary folder is removed");
    }
}

#[test]
fn gif_becomes_a_playable_video() {
    let folder = TemporaryFolder::new();
    let gif = folder.sample("cat.gif");
    let data = std::fs::read(&gif).expect("sample is readable");
    let video = prepare(&gif, &data, &folder.media()).expect("GIF is converted");

    let converted = video.converted.expect("a video is returned");
    assert_eq!(&converted[4..8], b"ftyp");
    assert_eq!((video.width, video.height, video.seconds), (80, 60, 2));
    assert!(video.frame.starts_with(&[0xff, 0xd8]));
    assert_eq!(std::fs::read_dir(folder.media()).expect("folder is readable").count(), 0);
}

#[test]
fn mp4_is_sent_as_it_is() {
    let folder = TemporaryFolder::new();
    let path = folder.sample("clip.mp4");
    let video = prepare(&path, &[], &folder.media()).expect("video is read");
    assert!(video.converted.is_none());
    assert_eq!((video.width, video.height, video.seconds), (80, 60, 2));
}

#[test]
fn broken_files_are_refused() {
    let folder = TemporaryFolder::new();
    let path = folder.0.join("broken.gif");
    std::fs::write(&path, b"not a gif").expect("file is written");
    assert!(prepare(&path, b"not a gif", &folder.media()).is_err());
    assert_eq!(std::fs::read_dir(folder.media()).expect("folder is readable").count(), 0);
}

#[test]
fn shape_is_read_from_ffprobe() {
    let json = br#"{"streams":[{"codec_name":"h264","width":1920,"height":1080}],"format":{"duration":"12.6"}}"#;
    let expected = Shape {
        codec: "h264".to_string(),
        width: 1920,
        height: 1080,
        seconds: 13,
    };
    assert_eq!(read_shape(json), Some(expected));
    assert_eq!(read_shape(br#"{"streams":[],"format":{}}"#), None);
    assert_eq!(read_shape(b""), None);
}

#[test]
fn only_mp4_and_gif_are_videos() {
    assert!(is_video(Path::new("a.MP4")));
    assert!(is_video(Path::new("a.gif")));
    assert!(!is_video(Path::new("a.mkv")));
    assert!(!is_video(Path::new("a.png")));
}

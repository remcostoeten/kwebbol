use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;

use crate::programs::program;

const PLAYABLE_CODEC: &str = "h264";

#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub seconds: u32,
}

pub struct PreparedVideo {
    pub converted: Option<Vec<u8>>,
    pub frame: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub seconds: u32,
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<ProbeStream>,
    format: ProbeFormat,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_name: String,
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
}

/**
 * @name is_video
 * @description Whether a file is sent as a video. A GIF is converted first.
 *
 * @example
 * assert!(is_video(Path::new("a.gif")));
 */
pub fn is_video(path: &Path) -> bool {
    is_gif(path) || crate::wa::mime_for(path) == "video/mp4"
}

pub fn is_gif(path: &Path) -> bool {
    crate::wa::mime_for(path) == "image/gif"
}

/**
 * @name prepare
 * @description Reads the size, length and first frame of a video, and converts a GIF to a video. Temporary files go in the given private folder.
 *
 * @example
 * let video = prepare(Path::new("/home/me/cat.gif"), &data, &media_dir())?;
 */
pub fn prepare(path: &Path, data: &[u8], folder: &Path) -> Result<PreparedVideo, String> {
    if !is_gif(path) {
        return describe(path);
    }
    crate::security::secure_media_directory(folder).map_err(|error| error.to_string())?;
    let stamp = chrono::Local::now().timestamp_micros();
    let output = folder.join(format!("converting-{}-{stamp}.mp4", std::process::id()));
    let video = convert_gif(data, &output).and_then(|()| {
        let described = describe(&output)?;
        let converted = std::fs::read(&output).map_err(|error| error.to_string())?;
        Ok(PreparedVideo {
            converted: Some(converted),
            ..described
        })
    });
    if output.exists()
        && let Err(error) = std::fs::remove_file(&output)
    {
        log::error!("could not remove a converted video: {error}");
    }
    video
}

fn describe(path: &Path) -> Result<PreparedVideo, String> {
    let details = program("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-of", "json"])
        .args(["-show_entries", "stream=codec_name,width,height:format=duration"])
        .arg(path)
        .output()
        .map_err(|error| format!("could not start ffprobe: {error}"))?;
    let shape = read_shape(&details.stdout).ok_or("ffprobe could not read the video")?;
    if shape.codec != PLAYABLE_CODEC {
        return Err(format!("{} video cannot be played in the chat", shape.codec));
    }
    let frame = first_frame(path)?;
    let (width, height) = upright(&shape, &frame);
    Ok(PreparedVideo {
        converted: None,
        frame,
        width,
        height,
        seconds: shape.seconds,
    })
}

/**
 * @name read_shape
 * @description Reads the codec, size and length from the JSON that ffprobe prints.
 *
 * @example
 * let shape = read_shape(&output.stdout);
 */
pub fn read_shape(json: &[u8]) -> Option<Shape> {
    let probe: Probe = serde_json::from_slice(json).ok()?;
    let stream = probe.streams.into_iter().next()?;
    let seconds = probe
        .format
        .duration
        .and_then(|duration| duration.parse::<f64>().ok())
        .unwrap_or_default();
    Some(Shape {
        codec: stream.codec_name,
        width: stream.width,
        height: stream.height,
        seconds: (seconds.round() as u32).max(1),
    })
}

fn upright(shape: &Shape, frame: &[u8]) -> (u32, u32) {
    let frame_is_tall = image::load_from_memory(frame).map(|image| image.height() > image.width());
    match frame_is_tall {
        Ok(tall) if tall != (shape.height > shape.width) && shape.height != shape.width => (shape.height, shape.width),
        _ => (shape.width, shape.height),
    }
}

fn first_frame(path: &Path) -> Result<Vec<u8>, String> {
    let output = program("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", "scale='min(320,iw)':-2"])
        .args(["-c:v", "mjpeg", "-f", "image2pipe", "pipe:1"])
        .output()
        .map_err(|error| format!("could not start ffmpeg: {error}"))?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("ffmpeg could not read the first frame".to_string());
    }
    Ok(output.stdout)
}

fn convert_gif(data: &[u8], output: &Path) -> Result<(), String> {
    let mut child = program("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-f", "gif", "-i", "pipe:0"])
        .args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-pix_fmt", "yuv420p"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-an", "-movflags", "+faststart", "-y"])
        .arg(output)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("could not start ffmpeg: {error}"))?;
    let written = child.stdin.take().is_some_and(|mut input| input.write_all(data).is_ok());
    let finished = child.wait().map_err(|error| error.to_string())?.success();
    if written && finished {
        Ok(())
    } else {
        Err("ffmpeg could not convert the GIF".to_string())
    }
}

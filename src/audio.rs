use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;

use crate::model::{FileInfo, duration};
use crate::programs::program;

const PLAYABLE_CODECS: [&str; 4] = ["aac", "amr_nb", "mp3", "opus"];

#[derive(Deserialize)]
struct Probe {
    streams: Vec<ProbeStream>,
    #[serde(default)]
    packets: Vec<ProbePacket>,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_name: String,
}

#[derive(Deserialize)]
struct ProbePacket {
    pts_time: Option<String>,
    duration_time: Option<String>,
}

/**
 * @name is_audio
 * @description Whether an attached file is meant to be sent as audio.
 *
 * @example
 * assert!(is_audio(Path::new("song.mp3")));
 */
pub fn is_audio(path: &Path) -> bool {
    crate::wa::mime_for(path).starts_with("audio/")
}

/**
 * @name read_length
 * @description Reads the length in seconds from the JSON that ffprobe prints. Gives nothing for audio that WhatsApp cannot play.
 *
 * @example
 * let seconds = read_length(&output.stdout);
 */
pub fn read_length(json: &[u8]) -> Option<u32> {
    let probe: Probe = serde_json::from_slice(json).ok()?;
    let stream = probe.streams.first()?;
    if !PLAYABLE_CODECS.contains(&stream.codec_name.as_str()) {
        return None;
    }
    let end = probe.packets.iter().rev().find_map(|packet| {
        let at: f64 = packet.pts_time.as_deref()?.parse().ok()?;
        let long = packet
            .duration_time
            .as_deref()
            .and_then(|long| long.parse::<f64>().ok());
        Some(at + long.unwrap_or(0.))
    })?;
    Some((end.round() as u32).max(1))
}

/**
 * @name probe
 * @description Asks ffprobe how long an audio file held in memory is, so a file that is encrypted on disk works too. Blocks, so call it off the window thread.
 *
 * @example
 * let seconds = probe(&data)?;
 */
pub fn probe(data: &[u8]) -> Result<u32, String> {
    let moved = crate::player::streamable(data);
    let data = moved.as_deref().unwrap_or(data);
    let mut child = program("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-of", "json"])
        .args(["-show_entries", "stream=codec_name:packet=pts_time,duration_time"])
        .args(["-i", "pipe:0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("could not start ffprobe: {error}"))?;
    let input = child.stdin.take();
    let output = std::thread::scope(|scope| {
        scope.spawn(move || input.map(|mut input| input.write_all(data)));
        child.wait_with_output()
    })
    .map_err(|error| error.to_string())?;
    read_length(&output.stdout).ok_or_else(|| "WhatsApp cannot play this audio".to_string())
}

/**
 * @name shown
 * @description How audio that is not a voice note appears in a chat: a file with its name and length.
 *
 * @example
 * let file = shown("song.mp3", 205);
 */
pub fn shown(name: &str, seconds: u32) -> FileInfo {
    let meta = if seconds > 0 {
        format!("Audio · {}", duration(seconds))
    } else {
        "Audio".to_string()
    };
    FileInfo {
        name: name.to_string().into(),
        meta: meta.into(),
    }
}

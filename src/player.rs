use std::io::{ErrorKind, Read, Write};
use std::ops::Range;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::Arc;

use async_channel::Receiver;
use serde::Deserialize;

use crate::programs::program;

pub const FRAME_RATE: f32 = 30.;
const LONGEST_SIDE: u32 = 960;
const WAITING_FRAMES: usize = 4;
const MISSING_FFMPEG: &str = "Playing videos needs ffmpeg. Install it and try again.";

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Clip {
    pub width: u32,
    pub height: u32,
    pub seconds: f32,
    pub sound: bool,
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    #[serde(default)]
    format: ProbeFormat,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_type: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}

#[derive(Deserialize, Default)]
struct ProbeFormat {
    duration: Option<String>,
}

#[derive(Deserialize)]
struct SideData {
    rotation: Option<f64>,
}

struct Atom {
    kind: [u8; 4],
    range: Range<usize>,
    header: usize,
}

/**
 * @name read_clip
 * @description Reads the upright size, length and whether there is sound from the JSON that ffprobe prints.
 *
 * @example
 * let clip = read_clip(&output.stdout)?;
 */
pub fn read_clip(json: &[u8]) -> Option<Clip> {
    let probe: Probe = serde_json::from_slice(json).ok()?;
    let video = probe
        .streams
        .iter()
        .find(|stream| stream.codec_type == "video" && stream.width > 0 && stream.height > 0)?;
    let rotation = video
        .side_data_list
        .iter()
        .find_map(|data| data.rotation)
        .unwrap_or(0.);
    let sideways = (rotation.round() as i64).rem_euclid(180) == 90;
    let (width, height) = if sideways {
        (video.height, video.width)
    } else {
        (video.width, video.height)
    };
    Some(Clip {
        width,
        height,
        seconds: probe
            .format
            .duration
            .and_then(|duration| duration.parse::<f32>().ok())
            .unwrap_or(0.),
        sound: probe
            .streams
            .iter()
            .any(|stream| stream.codec_type == "audio"),
    })
}

/**
 * @name frame_size
 * @description Scales a video size down to fit the player, keeping the shape and even numbers that ffmpeg needs.
 *
 * @example
 * assert_eq!(frame_size(1920, 1080), (960, 540));
 */
pub fn frame_size(width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height).max(1);
    let scale = (LONGEST_SIDE as f32 / longest as f32).min(1.);
    let even = |side: u32| ((side as f32 * scale).round() as u32 / 2 * 2).max(2);
    (even(width), even(height))
}

/**
 * @name streamable
 * @description Moves the index of an MP4 file in front of its media, so that ffmpeg can play it from a pipe. Returns None when nothing has to move.
 *
 * @example
 * let data = streamable(&data).unwrap_or(data);
 */
pub fn streamable(data: &[u8]) -> Option<Vec<u8>> {
    let top = atoms(data, 0..data.len())?;
    let index = top.iter().position(|atom| &atom.kind == b"moov")?;
    let media = top.iter().position(|atom| &atom.kind == b"mdat")?;
    if index < media {
        return None;
    }
    let insert_at = top[media].range.start;
    let moved = top[index].range.clone();
    let mut moov = data[moved.clone()].to_vec();
    let grow = moov.len() as u64;
    let shifted = insert_at as u64..moved.start as u64;
    let length = moov.len();
    shift_chunks(&mut moov, 0..length, &|offset| {
        if shifted.contains(&offset) {
            offset + grow
        } else {
            offset
        }
    })?;
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&data[..insert_at]);
    out.extend_from_slice(&moov);
    out.extend_from_slice(&data[insert_at..moved.start]);
    out.extend_from_slice(&data[moved.end..]);
    Some(out)
}

fn atoms(data: &[u8], within: Range<usize>) -> Option<Vec<Atom>> {
    let mut found = Vec::new();
    let mut at = within.start;
    while at + 8 <= within.end {
        let size = u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?);
        let kind: [u8; 4] = data.get(at + 4..at + 8)?.try_into().ok()?;
        let (size, header) = match size {
            0 => (within.end - at, 8),
            1 => (
                usize::try_from(u64::from_be_bytes(
                    data.get(at + 8..at + 16)?.try_into().ok()?,
                ))
                .ok()?,
                16,
            ),
            size => (size as usize, 8),
        };
        if size < header || size > within.end - at {
            return None;
        }
        found.push(Atom {
            kind,
            range: at..at + size,
            header,
        });
        at += size;
    }
    Some(found)
}

fn shift_chunks(index: &mut [u8], within: Range<usize>, shift: &impl Fn(u64) -> u64) -> Option<()> {
    for atom in atoms(index, within)? {
        let body = atom.range.start + atom.header..atom.range.end;
        let width = match &atom.kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                shift_chunks(index, body, shift)?;
                continue;
            }
            b"stco" => 4,
            b"co64" => 8,
            _ => continue,
        };
        let count = u32::from_be_bytes(index.get(body.start + 4..body.start + 8)?.try_into().ok()?)
            as usize;
        let first = body.start + 8;
        if count.checked_mul(width)? > body.end.saturating_sub(first) {
            return None;
        }
        for at in (first..first + count * width).step_by(width) {
            let cell = index.get(at..at + width)?;
            let moved = if width == 8 {
                shift(u64::from_be_bytes(cell.try_into().ok()?))
                    .to_be_bytes()
                    .to_vec()
            } else {
                let offset = u32::from_be_bytes(cell.try_into().ok()?) as u64;
                u32::try_from(shift(offset)).ok()?.to_be_bytes().to_vec()
            };
            index[at..at + width].copy_from_slice(&moved);
        }
    }
    Some(())
}

/**
 * @name probe
 * @description Asks ffprobe for the size, length and sound of a video that is held in memory. Blocks, so call it off the window thread.
 *
 * @example
 * let clip = probe(data.clone())?;
 */
pub fn probe(data: Arc<[u8]>) -> Result<Clip, String> {
    let mut child = program("ffprobe")
        .args(["-v", "error", "-of", "json"])
        .args([
            "-show_entries",
            "stream=codec_type,width,height:stream_side_data=rotation:format=duration",
        ])
        .args(["-i", "pipe:0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(missing)?;
    feed(child.stdin.take(), data);
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    read_clip(&output.stdout).ok_or_else(|| {
        "This video cannot be played here. Open it in another app instead.".to_string()
    })
}

pub struct Playback {
    picture: Child,
    sound: Option<Child>,
    pub frames: Receiver<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

impl Playback {
    /**
     * @name start
     * @description Plays a video held in memory from a given second. Its pictures arrive as BGRA bytes and the sound goes to the speaker. Both stop when the playback is dropped.
     *
     * @example
     * let playback = Playback::start(data, &clip, 0., false)?;
     */
    pub fn start(data: Arc<[u8]>, clip: &Clip, from: f32, muted: bool) -> Result<Self, String> {
        let (width, height) = frame_size(clip.width, clip.height);
        let fit = format!(
            "fps={FRAME_RATE},scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2"
        );
        let from = format!("{:.3}", from.max(0.));
        let mut picture = program("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-ss",
                &from,
                "-i",
                "pipe:0",
            ])
            .args([
                "-an", "-vf", &fit, "-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(missing)?;
        feed(picture.stdin.take(), data.clone());
        let Some(mut video) = picture.stdout.take() else {
            end(&mut picture);
            return Err("Could not play this video".to_string());
        };
        let (sender, frames) = async_channel::bounded(WAITING_FRAMES);
        let size = (width * height * 4) as usize;
        std::thread::spawn(move || {
            loop {
                let mut frame = vec![0; size];
                if video.read_exact(&mut frame).is_err() || sender.send_blocking(frame).is_err() {
                    return;
                }
            }
        });
        let sound = (clip.sound && !muted).then(|| hear(data, &from)).flatten();
        Ok(Self {
            picture,
            sound,
            frames,
            width,
            height,
        })
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        end(&mut self.picture);
        if let Some(sound) = self.sound.as_mut() {
            end(sound);
        }
    }
}

fn hear(data: Arc<[u8]>, from: &str) -> Option<Child> {
    let mut child = program("ffplay")
        .args([
            "-nodisp",
            "-vn",
            "-autoexit",
            "-loglevel",
            "quiet",
            "-ss",
            from,
            "-i",
            "pipe:0",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| log::error!("could not play the sound of a video: {error}"))
        .ok()?;
    feed(child.stdin.take(), data);
    Some(child)
}

fn feed(input: Option<ChildStdin>, data: Arc<[u8]>) {
    if let Some(mut input) = input {
        std::thread::spawn(move || {
            let _ = input.write_all(&data);
        });
    }
}

fn end(child: &mut Child) {
    child.kill().ok();
    child.wait().ok();
}

fn missing(error: std::io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => MISSING_FFMPEG.to_string(),
        _ => format!("Could not play this video: {error}"),
    }
}

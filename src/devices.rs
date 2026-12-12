use std::collections::VecDeque;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_channel::Receiver;
use cpal::Stream;
use cpal::traits::{DeviceTrait, HostTrait};

use crate::call_audio::{CALL_RATE, frame_samples, lists_by_name, open_microphone, open_speaker, sound_host};
use crate::programs::program;

pub const PICTURE_WIDTH: u32 = 640;
pub const PICTURE_HEIGHT: u32 = 360;
const KEPT_SAMPLES: usize = CALL_RATE as usize * 10;
const WAITING_FRAMES: usize = 32;
const QUIETEST_DECIBELS: f32 = 60.;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Microphones {
    pub default: Option<String>,
    pub all: Vec<DeviceInfo>,
}

/**
 * @name microphones
 * @description Lists the connected microphones and the name of the system default, without recording.
 *
 * @example
 * for microphone in microphones().all { println!("{}", microphone.name); }
 */
pub fn microphones() -> Microphones {
    let host = sound_host();
    let name = |device: &cpal::Device| device.description().ok().map(|about| about.name().to_string());
    let all = host
        .input_devices()
        .map(|devices| {
            devices
                .filter(lists_by_name)
                .filter_map(|device| {
                    Some(DeviceInfo {
                        id: device.id().ok()?.id().to_string(),
                        name: name(&device)?,
                    })
                })
                .filter(|device| !device.id.ends_with(".monitor"))
                .collect()
        })
        .unwrap_or_default();
    Microphones {
        default: host.default_input_device().as_ref().and_then(name),
        all,
    }
}

/**
 * @name loudness
 * @description Turns a peak sample from 0 to 1 into a bar length from 0 to 1 that follows how loud it sounds.
 *
 * @example
 * assert_eq!(loudness(1.), 1.);
 */
pub fn loudness(peak: f32) -> f32 {
    if peak <= 0. {
        return 0.;
    }
    (1. + 20. * peak.log10() / QUIETEST_DECIBELS).clamp(0., 1.)
}

pub struct MicrophoneTest {
    _stream: Stream,
    frames: Receiver<Vec<i16>>,
    kept: VecDeque<i16>,
}

impl MicrophoneTest {
    /**
     * @name start
     * @description Starts listening to a microphone. An empty name means the system default. It stops when the test is dropped.
     *
     * @example
     * let mut test = MicrophoneTest::start("", |message| eprintln!("{message}"))?;
     */
    pub fn start(microphone: &str, report: impl Fn(String) + Clone + Send + 'static) -> Result<Self, String> {
        let (sender, frames) = async_channel::bounded(WAITING_FRAMES);
        Ok(Self {
            _stream: open_microphone(microphone, CALL_RATE, sender, report)?,
            frames,
            kept: VecDeque::new(),
        })
    }

    /**
     * @name hear
     * @description Takes in what was recorded since the last call and returns its loudness, or None when nothing arrived yet.
     *
     * @example
     * if let Some(level) = test.hear() { println!("{level}"); }
     */
    pub fn hear(&mut self) -> Option<f32> {
        let mut peak = None;
        while let Ok(frame) = self.frames.try_recv() {
            let loudest = frame.iter().map(|sample| sample.unsigned_abs()).max().unwrap_or(0);
            let loudest = loudest as f32 / i16::MAX as f32;
            peak = Some(f32::max(peak.unwrap_or(0.), loudest));
            self.kept.extend(frame);
        }
        let surplus = self.kept.len().saturating_sub(KEPT_SAMPLES);
        self.kept.drain(..surplus);
        peak.map(loudness)
    }

    /**
     * @name finish
     * @description Stops listening and returns the last ten seconds.
     *
     * @example
     * let recording = test.finish();
     */
    pub fn finish(self) -> Vec<i16> {
        self.kept.into()
    }
}

pub struct Listening {
    _stream: Stream,
    pub length: Duration,
}

/**
 * @name listen
 * @description Plays recorded samples on the default speaker. It stops when the result is dropped.
 *
 * @example
 * let playing = listen(&recording, 16_000, |message| eprintln!("{message}"))?;
 */
pub fn listen(recording: &[i16], rate: u32, report: impl Fn(String) + Send + 'static) -> Result<Listening, String> {
    let (sender, frames) = async_channel::unbounded();
    for frame in recording.chunks(frame_samples(rate)) {
        sender.try_send(frame.to_vec()).ok();
    }
    Ok(Listening {
        _stream: open_speaker(rate, frames, report)?,
        length: Duration::from_secs_f32(recording.len() as f32 / rate as f32),
    })
}

/**
 * @name connected_cameras
 * @description Lists the cameras of this computer without turning them on. Windows and macOS need ffmpeg for it.
 *
 * @example
 * for camera in connected_cameras()? { println!("{}", camera.name); }
 */
pub fn connected_cameras() -> Result<Vec<DeviceInfo>, String> {
    let question: &[&str] = if cfg!(target_os = "macos") {
        &["-f", "avfoundation", "-list_devices", "true", "-i", ""]
    } else if cfg!(target_os = "windows") {
        &["-f", "dshow", "-list_devices", "true", "-i", "dummy"]
    } else {
        return Ok(cameras(Path::new(CAMERA_FOLDER)));
    };
    let answer = program("ffmpeg")
        .arg("-hide_banner")
        .args(question)
        .stdin(Stdio::null())
        .output()
        .map_err(camera_start_problem)?;
    Ok(listed_cameras(&String::from_utf8_lossy(&answer.stderr)))
}

/**
 * @name listed_cameras
 * @description Reads the cameras from the device list that ffmpeg prints on Windows and macOS. Microphones and screens are left out.
 *
 * @example
 * let cameras = listed_cameras("[dshow @ 0] \"Integrated Camera\" (video)");
 */
pub fn listed_cameras(answer: &str) -> Vec<DeviceInfo> {
    let mut among_videos = false;
    let mut found = Vec::new();
    for line in answer.lines() {
        let Some((_, text)) = line.split_once("] ") else {
            continue;
        };
        if let Some(name) = text.trim().strip_suffix(" (video)") {
            let name = name.trim_matches('"').to_string();
            found.push(DeviceInfo { id: name.clone(), name });
        } else if text.contains("video devices:") {
            among_videos = true;
        } else if text.contains("audio devices:") {
            among_videos = false;
        } else if among_videos
            && let Some((number, name)) = text.trim_start_matches('[').split_once("] ")
            && number.parse::<u32>().is_ok()
            && !name.starts_with("Capture screen")
        {
            found.push(DeviceInfo {
                id: number.to_string(),
                name: name.to_string(),
            });
        }
    }
    found
}

fn camera_start_problem(error: std::io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "Using the camera needs ffmpeg. Install it and try again.".to_string(),
        _ => format!("Could not start the camera: {error}"),
    }
}

fn camera_input(camera: &str) -> Vec<String> {
    if cfg!(target_os = "macos") {
        ["-f", "avfoundation", "-framerate", "30", "-i"].map(String::from).into_iter().chain([format!("{camera}:none")]).collect()
    } else if cfg!(target_os = "windows") {
        ["-f", "dshow", "-i"].map(String::from).into_iter().chain([format!("video={camera}")]).collect()
    } else {
        ["-f", "v4l2", "-i", camera].map(String::from).to_vec()
    }
}

/**
 * @name cameras
 * @description Lists the cameras in a Linux device folder without turning them on.
 *
 * @example
 * for camera in cameras(Path::new(CAMERA_FOLDER)) { println!("{}", camera.name); }
 */
pub fn cameras(folder: &Path) -> Vec<DeviceInfo> {
    let mut found: Vec<(u32, DeviceInfo)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let node = entry.file_name().into_string().ok()?;
            let number = node.strip_prefix("video")?.parse().ok()?;
            let read = |file: &str| std::fs::read_to_string(entry.path().join(file)).ok();
            if read("index")?.trim() != "0" {
                return None;
            }
            Some((
                number,
                DeviceInfo {
                    id: format!("/dev/{node}"),
                    name: camera_name(read("name")?.trim()),
                },
            ))
        })
        .collect();
    found.sort_by_key(|(number, _)| *number);
    found.into_iter().map(|(_, camera)| camera).collect()
}

pub const CAMERA_FOLDER: &str = "/sys/class/video4linux";

fn camera_name(name: &str) -> String {
    match name.split_once(": ") {
        Some((brand, repeated)) if brand.starts_with(repeated) => brand.to_string(),
        _ => name.to_string(),
    }
}

pub struct CameraTest {
    child: Child,
    pub pictures: Receiver<Vec<u8>>,
    complaint: Arc<Mutex<String>>,
}

impl CameraTest {
    /**
     * @name start
     * @description Turns on a camera and delivers its newest picture as BGRA bytes. The camera turns off when the test is dropped.
     *
     * @example
     * let test = CameraTest::start("/dev/video0")?;
     */
    pub fn start(camera: &str) -> Result<Self, String> {
        let fit = format!(
            "hflip,fps=20,scale={PICTURE_WIDTH}:{PICTURE_HEIGHT}:force_original_aspect_ratio=decrease,pad={PICTURE_WIDTH}:{PICTURE_HEIGHT}:(ow-iw)/2:(oh-ih)/2"
        );
        let mut child = program("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error"])
            .args(camera_input(camera))
            .args(["-vf", &fit, "-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(camera_start_problem)?;
        let mut video = child.stdout.take().ok_or("Could not read from the camera")?;
        let messages = child.stderr.take().ok_or("Could not read from the camera")?;
        let complaint = Arc::new(Mutex::new(String::new()));
        let latest = complaint.clone();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(messages).lines().map_while(Result::ok) {
                if let Ok(mut latest) = latest.lock()
                    && latest.is_empty()
                {
                    *latest = line;
                }
            }
        });
        let (sender, pictures) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let mut picture = vec![0; (PICTURE_WIDTH * PICTURE_HEIGHT * 4) as usize];
            while video.read_exact(&mut picture).is_ok() {
                if sender.force_send(picture.clone()).is_err() {
                    return;
                }
            }
            reader.join().ok();
        });
        Ok(Self {
            child,
            pictures,
            complaint,
        })
    }

    /**
     * @name problem
     * @description Explains why the camera stopped, once its pictures have ended.
     *
     * @example
     * println!("{}", test.problem());
     */
    pub fn problem(&self) -> String {
        camera_problem(&self.complaint.lock().map(|text| text.clone()).unwrap_or_default())
    }
}

impl Drop for CameraTest {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

/**
 * @name camera_problem
 * @description Turns an ffmpeg camera error into a sentence that says what to do.
 *
 * @example
 * assert_eq!(camera_problem("/dev/video0: Device or resource busy"), "Another app is using this camera. Close it there and try again.");
 */
pub fn camera_problem(complaint: &str) -> String {
    let known = [
        ("busy", "Another app is using this camera. Close it there and try again."),
        ("already in use", "Another app is using this camera. Close it there and try again."),
        ("not authorized", "Kwebbol is not allowed to use this camera."),
        ("Permission denied", "Kwebbol is not allowed to use this camera."),
        ("No such", "This camera is not connected anymore."),
        ("Not a video capture device", "This camera is not sending video. Start the app that belongs to it first."),
    ];
    known
        .iter()
        .find(|(sign, _)| complaint.contains(sign))
        .map(|(_, advice)| advice.to_string())
        .unwrap_or_else(|| {
            if complaint.is_empty() {
                "The camera stopped.".to_string()
            } else {
                format!("The camera stopped: {complaint}")
            }
        })
}

use std::io::{self, Write};
use std::path::Path;

use async_channel::{Receiver, Sender};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig, SupportedStreamConfig};

pub(crate) const CALL_RATE: u32 = 16_000;
const FRAMES_PER_SECOND: f32 = 1000. / 60.;
const QUEUED_FRAMES: usize = 4;
const CALLBACKS_PER_SECOND: u32 = 50;
const SOUND_SERVER: &str = "pulseaudio";
const SOUND_COOKIE_BYTES: usize = 256;

pub struct CallAudio {
    pub microphone: Receiver<Vec<i16>>,
    pub speaker: Sender<Vec<i16>>,
    pub streams: AudioStreams,
}

pub struct AudioStreams {
    _input: Stream,
    _output: Stream,
}

/**
 * @name start
 * @description Opens the chosen microphone and the default speaker for a call. An empty name means the system default. Audio stops when the streams are dropped.
 *
 * @example
 * let audio = start("", |message| eprintln!("{message}"))?;
 */
pub fn start(microphone: &str, report: impl Fn(String) + Clone + Send + 'static) -> Result<CallAudio, String> {
    let (microphone_tx, microphone_rx) = async_channel::bounded(QUEUED_FRAMES);
    let (speaker, speaker_rx) = async_channel::bounded(QUEUED_FRAMES);
    let input = open_microphone(microphone, CALL_RATE, microphone_tx, report.clone())?;
    let output = open_speaker(CALL_RATE, speaker_rx, report)?;
    Ok(CallAudio {
        microphone: microphone_rx,
        speaker,
        streams: AudioStreams {
            _input: input,
            _output: output,
        },
    })
}

pub(crate) fn sound_host() -> cpal::Host {
    if cfg!(target_os = "linux")
        && std::env::var_os("PULSE_COOKIE").is_none()
        && let Some(home) = std::env::var_os("HOME")
        && let Err(error) = ensure_sound_cookie(Path::new(&home))
    {
        log::error!("could not prepare the sound server cookie: {error}");
    }
    cpal::default_host()
}

/**
 * @name ensure_sound_cookie
 * @description Creates the cookie that the sound server asks every client for, when no other app has made one yet.
 *
 * @example
 * ensure_sound_cookie(Path::new("/home/me"))?;
 */
pub fn ensure_sound_cookie(home: &Path) -> io::Result<()> {
    let folder = home.join(".config/pulse");
    let cookie = folder.join("cookie");
    if cookie.exists() || home.join(".pulse-cookie").exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&folder)?;
    let mut bytes = [0; SOUND_COOKIE_BYTES];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(cookie)?.write_all(&bytes)
}

pub(crate) fn open_microphone(
    microphone: &str,
    rate: u32,
    samples: Sender<Vec<i16>>,
    report: impl Fn(String) + Clone + Send + 'static,
) -> Result<Stream, String> {
    let host = sound_host();
    let chosen = (!microphone.is_empty())
        .then(|| host.input_devices().ok()?.find(|device| device.id().is_ok_and(|id| id.id() == microphone)))
        .flatten();
    if chosen.is_none() && !microphone.is_empty() {
        report("Your chosen microphone is not connected, so Kwebbol uses the system default".to_string());
    }
    let device = chosen
        .or_else(|| host.default_input_device())
        .ok_or("No microphone is available")?;
    let supported = device
        .default_input_config()
        .map_err(|error| format!("Could not open the microphone: {error}"))?;
    let format = supported.sample_format();
    let stream = build_input(&device, format, stream_config(&device, supported), rate, samples, report)?;
    stream
        .play()
        .map_err(|error| format!("Could not start the microphone: {error}"))?;
    Ok(stream)
}

pub(crate) fn open_speaker(
    rate: u32,
    samples: Receiver<Vec<i16>>,
    report: impl Fn(String) + Send + 'static,
) -> Result<Stream, String> {
    let device = sound_host()
        .default_output_device()
        .ok_or("No speaker is available")?;
    let supported = device
        .default_output_config()
        .map_err(|error| format!("Could not open the speaker: {error}"))?;
    let format = supported.sample_format();
    let stream = build_output(&device, format, stream_config(&device, supported), rate, samples, report)?;
    stream
        .play()
        .map_err(|error| format!("Could not start the speaker: {error}"))?;
    Ok(stream)
}

pub(crate) fn lists_by_name(device: &cpal::Device) -> bool {
    cfg!(not(target_os = "linux")) || uses_sound_server(device)
}

fn uses_sound_server(device: &cpal::Device) -> bool {
    device.id().is_ok_and(|id| id.host().to_string() == SOUND_SERVER)
}

fn stream_config(device: &cpal::Device, supported: SupportedStreamConfig) -> StreamConfig {
    let mut config: StreamConfig = supported.into();
    if uses_sound_server(device) {
        config.buffer_size = BufferSize::Fixed(config.sample_rate / CALLBACKS_PER_SECOND);
    }
    config
}

fn build_input(
    device: &cpal::Device,
    format: SampleFormat,
    config: StreamConfig,
    rate: u32,
    samples: Sender<Vec<i16>>,
    report: impl Fn(String) + Send + 'static,
) -> Result<Stream, String> {
    let channels = config.channels as usize;
    let capture = Capture::new(config.sample_rate, rate);
    macro_rules! build {
        ($sample:ty) => {
            device.build_input_stream::<$sample, _, _>(
                config,
                input_callback(samples, capture, channels),
                move |error| report(format!("Microphone error: {error}")),
                None,
            )
        };
    }
    let stream = match format {
        SampleFormat::I8 => build!(i8),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I24 => build!(cpal::I24),
        SampleFormat::I32 => build!(i32),
        SampleFormat::U8 => build!(u8),
        SampleFormat::U16 => build!(u16),
        SampleFormat::U24 => build!(cpal::U24),
        SampleFormat::U32 => build!(u32),
        SampleFormat::F32 => build!(f32),
        SampleFormat::F64 => build!(f64),
        _ => return Err(format!("Unsupported microphone format: {format}")),
    };
    stream.map_err(|error| format!("Could not start the microphone: {error}"))
}

fn build_output(
    device: &cpal::Device,
    format: SampleFormat,
    config: StreamConfig,
    rate: u32,
    samples: Receiver<Vec<i16>>,
    report: impl Fn(String) + Send + 'static,
) -> Result<Stream, String> {
    let channels = config.channels as usize;
    let playback = Playback::new(config.sample_rate, rate);
    macro_rules! build {
        ($sample:ty) => {
            device.build_output_stream::<$sample, _, _>(
                config,
                output_callback(samples, playback, channels),
                move |error| report(format!("Speaker error: {error}")),
                None,
            )
        };
    }
    let stream = match format {
        SampleFormat::I8 => build!(i8),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I24 => build!(cpal::I24),
        SampleFormat::I32 => build!(i32),
        SampleFormat::U8 => build!(u8),
        SampleFormat::U16 => build!(u16),
        SampleFormat::U24 => build!(cpal::U24),
        SampleFormat::U32 => build!(u32),
        SampleFormat::F32 => build!(f32),
        SampleFormat::F64 => build!(f64),
        _ => return Err(format!("Unsupported speaker format: {format}")),
    };
    stream.map_err(|error| format!("Could not start the speaker: {error}"))
}

fn input_callback<T>(
    samples: Sender<Vec<i16>>,
    mut capture: Capture,
    channels: usize,
) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    move |data, _| {
        for frame in data.chunks_exact(channels.max(1)) {
            let mono = frame.iter().map(|sample| sample.to_sample::<f32>()).sum::<f32>() / frame.len() as f32;
            if let Some(full) = capture.push(mono) {
                samples.try_send(full).ok();
            }
        }
    }
}

fn output_callback<T>(
    samples: Receiver<Vec<i16>>,
    mut playback: Playback,
    channels: usize,
) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static
where
    T: SizedSample + Sample + FromSample<f32>,
{
    move |data, _| {
        for frame in data.chunks_exact_mut(channels.max(1)) {
            let value = playback.next(|| samples.try_recv().ok());
            frame.fill(T::from_sample(value));
        }
    }
}

/**
 * @name frame_samples
 * @description How many samples a 60 ms frame holds at the given rate.
 *
 * @example
 * assert_eq!(frame_samples(16_000), 960);
 */
pub fn frame_samples(rate: u32) -> usize {
    (rate as f32 / FRAMES_PER_SECOND).round() as usize
}

pub struct Capture {
    rate: u32,
    target: u32,
    phase: u32,
    sum: f32,
    count: u32,
    held: f32,
    frame: Vec<i16>,
}

impl Capture {
    /**
     * @name new
     * @description Converts microphone samples at the given rate to 60 ms frames at the target rate.
     *
     * @example
     * let mut capture = Capture::new(48_000, 16_000);
     */
    pub fn new(rate: u32, target: u32) -> Self {
        Self {
            rate: rate.max(1),
            target,
            phase: 0,
            sum: 0.,
            count: 0,
            held: 0.,
            frame: Vec::with_capacity(frame_samples(target)),
        }
    }

    /**
     * @name push
     * @description Adds one mono sample and returns a frame once it is full.
     *
     * @example
     * if let Some(frame) = capture.push(0.25) { sender.try_send(frame).ok(); }
     */
    pub fn push(&mut self, sample: f32) -> Option<Vec<i16>> {
        self.sum += sample;
        self.count += 1;
        self.phase += self.target;
        let mut full = None;
        while self.phase >= self.rate {
            self.phase -= self.rate;
            if self.count > 0 {
                self.held = self.sum / self.count as f32;
                self.sum = 0.;
                self.count = 0;
            }
            self.frame.push((self.held.clamp(-1., 1.) * i16::MAX as f32) as i16);
            let size = frame_samples(self.target);
            if self.frame.len() == size {
                full = Some(std::mem::replace(&mut self.frame, Vec::with_capacity(size)));
            }
        }
        full
    }
}

pub struct Playback {
    rate: u32,
    source: u32,
    phase: u32,
    current: f32,
    upcoming: f32,
    frame: Vec<i16>,
    at: usize,
}

impl Playback {
    /**
     * @name new
     * @description Converts frames recorded at the source rate to speaker samples at the given rate.
     *
     * @example
     * let mut playback = Playback::new(48_000, 16_000);
     */
    pub fn new(rate: u32, source: u32) -> Self {
        Self {
            rate: rate.max(1),
            source,
            phase: 0,
            current: 0.,
            upcoming: 0.,
            frame: Vec::new(),
            at: 0,
        }
    }

    /**
     * @name next
     * @description Returns the next speaker sample, fetching a new frame when needed and playing silence when none is ready.
     *
     * @example
     * let sample = playback.next(|| receiver.try_recv().ok());
     */
    pub fn next(&mut self, mut fetch: impl FnMut() -> Option<Vec<i16>>) -> f32 {
        let value = self.current + (self.upcoming - self.current) * (self.phase as f32 / self.rate as f32);
        self.phase += self.source;
        while self.phase >= self.rate {
            self.phase -= self.rate;
            self.current = self.upcoming;
            if self.at >= self.frame.len() {
                self.frame = fetch().unwrap_or_default();
                self.at = 0;
            }
            self.upcoming = self
                .frame
                .get(self.at)
                .map(|sample| *sample as f32 / i16::MAX as f32)
                .unwrap_or(0.);
            self.at += 1;
        }
        value
    }
}

use std::io::{ErrorKind, Read, Write};
use std::process::Stdio;

use async_channel::Receiver;
use cpal::Stream;

use crate::call_audio::open_microphone;
use crate::model::VoiceNote;
use crate::programs::program;

pub const VOICE_RATE: u32 = 24_000;
const SENT_BARS: usize = 64;
const WAITING_FRAMES: usize = 64;
const LONGEST_SECONDS: f32 = 30. * 60.;
const QUIET_DECIBELS: f32 = -48.;
const LOUD_DECIBELS: f32 = -12.;
const SILENT_BAR: f32 = 0.1;
pub const PLAYBACK_SPEEDS: [f32; 3] = [1., 1.5, 2.];

pub struct VoiceInput {
    _stream: Stream,
    frames: Receiver<Vec<i16>>,
}

/**
 * @name open_voice_input
 * @description Turns on a microphone for a voice note. An empty name means the system default. It turns off when the input is dropped.
 *
 * @example
 * let input = open_voice_input("", |message| eprintln!("{message}"))?;
 */
pub fn open_voice_input(microphone: &str, report: impl Fn(String) + Clone + Send + 'static) -> Result<VoiceInput, String> {
    let (sender, frames) = async_channel::bounded(WAITING_FRAMES);
    Ok(VoiceInput {
        _stream: open_microphone(microphone, VOICE_RATE, sender, report)?,
        frames,
    })
}

#[derive(Default)]
pub struct VoiceRecording {
    input: Option<VoiceInput>,
    samples: Vec<i16>,
    levels: Vec<f32>,
}

impl VoiceRecording {
    /**
     * @name record
     * @description Records from this microphone, after anything that was recorded before.
     *
     * @example
     * recording.record(open_voice_input("", report)?);
     */
    pub fn record(&mut self, input: VoiceInput) {
        self.input = Some(input);
    }

    /**
     * @name take_in
     * @description Adds the sound that arrived since the last call. Pauses by itself after half an hour.
     *
     * @example
     * recording.take_in();
     */
    pub fn take_in(&mut self) {
        let arrived: Vec<_> = self
            .input
            .iter()
            .flat_map(|input| std::iter::from_fn(|| input.frames.try_recv().ok()))
            .collect();
        for frame in arrived {
            self.add(&frame);
        }
        if self.seconds() >= LONGEST_SECONDS {
            self.input = None;
        }
    }

    /**
     * @name add
     * @description Adds a frame of samples and the bar that shows how loud it is.
     *
     * @example
     * recording.add(&frame);
     */
    pub fn add(&mut self, frame: &[i16]) {
        self.samples.extend_from_slice(frame);
        self.levels.push(level(frame));
    }

    /**
     * @name pause
     * @description Keeps what was recorded and turns the microphone off.
     *
     * @example
     * recording.pause();
     */
    pub fn pause(&mut self) {
        self.take_in();
        self.input = None;
    }

    pub fn is_live(&self) -> bool {
        self.input.is_some()
    }

    pub fn samples(&self) -> &[i16] {
        &self.samples
    }

    pub fn levels(&self) -> &[f32] {
        &self.levels
    }

    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / VOICE_RATE as f32
    }

    /**
     * @name note
     * @description The length and the waveform that are sent along with the recording.
     *
     * @example
     * let note = recording.note();
     */
    pub fn note(&self) -> VoiceNote {
        VoiceNote {
            seconds: (self.seconds().round() as u32).max(1),
            waveform: bars(&self.levels, SENT_BARS)
                .into_iter()
                .map(|bar| (bar * 100.).round() as u8)
                .collect(),
        }
    }
}

/**
 * @name level
 * @description How loud a frame sounds, from 0 for background noise to 1 for a raised voice.
 *
 * @example
 * assert_eq!(level(&[0; 1440]), 0.);
 */
pub fn level(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.;
    }
    let power = frame
        .iter()
        .map(|sample| (*sample as f32 / i16::MAX as f32).powi(2))
        .sum::<f32>()
        / frame.len() as f32;
    if power <= 0. {
        return 0.;
    }
    ((10. * power.log10() - QUIET_DECIBELS) / (LOUD_DECIBELS - QUIET_DECIBELS)).clamp(0., 1.)
}

/**
 * @name bars
 * @description Fits a waveform of any length into the given number of bars, with the loudest one at full height.
 *
 * @example
 * let shown = bars(recording.levels(), 64);
 */
pub fn bars(levels: &[f32], count: usize) -> Vec<f32> {
    if levels.is_empty() {
        return vec![0.; count];
    }
    let fitted: Vec<f32> = (0..count)
        .map(|ix| {
            let start = ix * levels.len() / count;
            let end = ((ix + 1) * levels.len() / count).max(start + 1);
            levels[start..end].iter().sum::<f32>() / (end - start) as f32
        })
        .collect();
    let loudest = fitted.iter().copied().fold(0., f32::max);
    if loudest < SILENT_BAR {
        return fitted;
    }
    fitted.into_iter().map(|bar| bar / loudest).collect()
}

/**
 * @name next_speed
 * @description The playback speed that follows the given one, going round from 2x back to 1x.
 *
 * @example
 * assert_eq!(next_speed(1.5), 2.);
 */
pub fn next_speed(speed: f32) -> f32 {
    let at = PLAYBACK_SPEEDS.iter().position(|known| *known == speed).unwrap_or(0);
    PLAYBACK_SPEEDS[(at + 1) % PLAYBACK_SPEEDS.len()]
}

/**
 * @name speed_label
 * @description How a playback speed is written on its button, such as 1.5x.
 *
 * @example
 * assert_eq!(speed_label(2.), "2x");
 */
pub fn speed_label(speed: f32) -> String {
    format!("{speed}x")
}

/**
 * @name playback_filter
 * @description The ffmpeg audio filter that starts a voice note at the given second and plays it faster without raising the pitch.
 *
 * @example
 * let filter = playback_filter(4., 1.5);
 */
pub fn playback_filter(from: f32, speed: f32) -> String {
    let tempo = format!("atempo={speed}");
    if from <= 0. {
        return tempo;
    }
    format!("atrim=start={from:.2},asetpts=PTS-STARTPTS,{tempo}")
}

/**
 * @name encode
 * @description Turns recorded samples into the Opus file that WhatsApp uses for voice notes, without writing it to disk.
 *
 * @example
 * let file = encode(recording.samples())?;
 */
pub fn encode(samples: &[i16]) -> Result<Vec<u8>, String> {
    let rate = VOICE_RATE.to_string();
    let mut child = program("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-f", "s16le", "-ar", &rate, "-ac", "1", "-i", "pipe:0"])
        .args(["-c:a", "libopus", "-b:a", "32k", "-application", "voip", "-f", "ogg", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound => "sending voice notes needs ffmpeg, install it and try again".to_string(),
            _ => error.to_string(),
        })?;
    let mut input = child.stdin.take().ok_or("ffmpeg did not accept the recording")?;
    let bytes: Vec<u8> = samples.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let writer = std::thread::spawn(move || input.write_all(&bytes));
    let mut encoded = Vec::new();
    child
        .stdout
        .take()
        .ok_or("ffmpeg did not return the recording")?
        .read_to_end(&mut encoded)
        .map_err(|error| error.to_string())?;
    let written = writer.join().is_ok_and(|result| result.is_ok());
    let finished = child.wait().map_err(|error| error.to_string())?.success();
    if !written || !finished || encoded.is_empty() {
        return Err("ffmpeg could not convert the recording".to_string());
    }
    Ok(encoded)
}

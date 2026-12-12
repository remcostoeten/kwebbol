use kwebbol::voice::{VOICE_RATE, VoiceRecording, bars, encode, level};

const FRAME: usize = VOICE_RATE as usize * 60 / 1000;

fn tone(volume: f32) -> Vec<i16> {
    (0..FRAME)
        .map(|ix| ((ix as f32 * 300. * std::f32::consts::TAU / VOICE_RATE as f32).sin() * volume * i16::MAX as f32) as i16)
        .collect()
}

#[test]
fn louder_speech_gives_a_higher_bar() {
    assert_eq!(level(&[]), 0.);
    assert_eq!(level(&[0; FRAME]), 0.);
    let (quiet, normal, loud) = (level(&tone(0.02)), level(&tone(0.1)), level(&tone(0.9)));
    assert!(quiet < normal && normal < loud, "{quiet} {normal} {loud}");
    assert_eq!(loud, 1.);
}

#[test]
fn a_waveform_keeps_its_shape_at_any_length() {
    assert_eq!(bars(&[], 4), [0.; 4]);
    assert_eq!(bars(&[0.25, 0.5], 4), [0.5, 0.5, 1., 1.]);
    assert_eq!(bars(&[0.5, 0.5, 0.25, 0.25, 0., 0.], 3), [1., 0.5, 0.]);
    assert_eq!(bars(&[0.05, 0.02], 2), [0.05, 0.02]);
}

#[test]
fn a_recording_continues_after_a_pause() {
    let mut recording = VoiceRecording::default();
    for _ in 0..10 {
        recording.add(&tone(0.5));
    }
    recording.pause();
    assert!(!recording.is_live());
    for _ in 0..15 {
        recording.add(&[0; FRAME]);
    }
    assert!((recording.seconds() - 1.5).abs() < 0.001);
    assert_eq!(recording.levels().len(), 25);
    let note = recording.note();
    assert_eq!(note.seconds, 2);
    assert_eq!(note.waveform.len(), 64);
    assert_eq!((note.waveform[0], note.waveform[63]), (100, 0));
}

#[test]
fn a_recording_becomes_an_opus_file() {
    let samples: Vec<i16> = (0..20).flat_map(|_| tone(0.5)).collect();
    let file = encode(&samples).expect("ffmpeg converts the recording");
    assert!(file.starts_with(b"OggS"));
    assert!(file.windows(8).any(|window| window == b"OpusHead"));
}

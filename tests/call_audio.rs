use kwebbel::call_audio::{Capture, Playback, ensure_sound_cookie};

const CALL_FRAME: usize = 960;

fn captured(rate: u32, samples: usize, value: f32) -> Vec<Vec<i16>> {
    let mut capture = Capture::new(rate, 16_000);
    (0..samples).filter_map(|_| capture.push(value)).collect()
}

#[test]
fn one_second_of_microphone_audio_becomes_sixteen_full_frames() {
    for rate in [8_000, 16_000, 44_100, 48_000] {
        let frames = captured(rate, rate as usize, 0.5);
        assert_eq!(frames.len(), 16, "at {rate} Hz");
        assert!(frames.iter().all(|frame| frame.len() == CALL_FRAME));
        assert!(frames.iter().flatten().all(|sample| (sample - 16_383).abs() <= 1));
    }
}

#[test]
fn loud_microphone_audio_is_clamped() {
    let frames = captured(16_000, CALL_FRAME, 4.);
    assert!(frames[0].iter().all(|sample| *sample == i16::MAX));
}

#[test]
fn playback_consumes_frames_at_the_speaker_rate() {
    for rate in [8_000, 16_000, 44_100, 48_000] {
        let mut playback = Playback::new(rate, 16_000);
        let mut fetched = 0;
        let mut last = 0.;
        for _ in 0..rate {
            last = playback.next(|| {
                fetched += 1;
                Some(vec![i16::MAX; CALL_FRAME])
            });
        }
        assert_eq!(fetched, 17, "at {rate} Hz");
        assert!((last - 1.).abs() < 0.001);
    }
}

#[test]
fn playback_is_silent_without_audio() {
    let mut playback = Playback::new(48_000, 16_000);
    assert!((0..4_800).all(|_| playback.next(|| None) == 0.));
}

#[test]
fn sound_cookie_is_created_once_and_kept() {
    let home = std::env::temp_dir().join(format!("kwebbel-cookie-{}", std::process::id()));
    let cookie = home.join(".config/pulse/cookie");
    ensure_sound_cookie(&home).expect("cookie is created");
    let first = std::fs::read(&cookie).expect("cookie is readable");
    ensure_sound_cookie(&home).expect("cookie is kept");
    let second = std::fs::read(&cookie).expect("cookie is readable");
    std::fs::remove_dir_all(&home).expect("temporary home is removed");
    assert_eq!(first.len(), 256);
    assert_eq!(first, second);
}

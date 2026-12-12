use std::path::Path;

use kwebbol::devices::{camera_problem, cameras, listed_cameras, loudness};

fn add_node(folder: &Path, node: &str, index: &str, name: &str) {
    let node = folder.join(node);
    std::fs::create_dir_all(&node).expect("camera folder is created");
    std::fs::write(node.join("index"), format!("{index}\n")).expect("index is written");
    std::fs::write(node.join("name"), format!("{name}\n")).expect("name is written");
}

#[test]
fn cameras_are_listed_once_in_order_with_readable_names() {
    let folder = std::env::temp_dir().join(format!("kwebbol-cameras-{}", std::process::id()));
    add_node(&folder, "video10", "0", "RotatedCam");
    add_node(&folder, "video2", "1", "Anker PowerConf C200: Anker Pow");
    add_node(&folder, "video1", "0", "Anker PowerConf C200: Anker Pow");
    add_node(&folder, "video3", "0", "Dock: Left camera");
    let found = cameras(&folder);
    std::fs::remove_dir_all(&folder).expect("camera folder is removed");
    let found: Vec<_> = found.iter().map(|camera| (camera.id.as_str(), camera.name.as_str())).collect();
    assert_eq!(
        found,
        [
            ("/dev/video1", "Anker PowerConf C200"),
            ("/dev/video3", "Dock: Left camera"),
            ("/dev/video10", "RotatedCam"),
        ]
    );
}

#[test]
fn a_computer_without_cameras_has_an_empty_list() {
    assert!(cameras(Path::new("/nonexistent/video4linux")).is_empty());
}

fn names(answer: &str) -> Vec<(String, String)> {
    listed_cameras(answer).into_iter().map(|camera| (camera.id, camera.name)).collect()
}

#[test]
fn windows_cameras_are_read_from_the_device_list() {
    let answer = r#"[dshow @ 000001f0] "Integrated Camera" (video)
[dshow @ 000001f0]   Alternative name "@device_pnp_\\?\usb#vid_04f2"
[dshow @ 000001f0] "Microphone (Realtek Audio)" (audio)
[dshow @ 000001f0]   Alternative name "@device_cm_{33D9A762}"
dummy: Immediate exit requested"#;
    assert_eq!(names(answer), [("Integrated Camera".to_string(), "Integrated Camera".to_string())]);
}

#[test]
fn mac_cameras_are_read_from_the_device_list() {
    let answer = "[AVFoundation indev @ 0x7f8] AVFoundation video devices:
[AVFoundation indev @ 0x7f8] [0] FaceTime HD Camera
[AVFoundation indev @ 0x7f8] [1] Capture screen 0
[AVFoundation indev @ 0x7f8] AVFoundation audio devices:
[AVFoundation indev @ 0x7f8] [0] MacBook Pro Microphone
: Input/output error";
    assert_eq!(names(answer), [("0".to_string(), "FaceTime HD Camera".to_string())]);
}

#[test]
fn loudness_runs_from_silence_to_full() {
    assert_eq!(loudness(0.), 0.);
    assert_eq!(loudness(0.0001), 0.);
    assert!((loudness(0.1) - 2. / 3.).abs() < 0.001);
    assert_eq!(loudness(1.), 1.);
    assert_eq!(loudness(2.), 1.);
}

#[test]
fn camera_errors_say_what_to_do() {
    assert!(camera_problem("/dev/video1: Device or resource busy").contains("Another app"));
    assert!(camera_problem("/dev/video9: No such file or directory").contains("not connected"));
    assert_eq!(camera_problem(""), "The camera stopped.");
    assert!(camera_problem("something odd").contains("something odd"));
}

use std::path::Path;

use kwebbel::devices::{camera_problem, cameras, loudness};

fn add_node(folder: &Path, node: &str, index: &str, name: &str) {
    let node = folder.join(node);
    std::fs::create_dir_all(&node).expect("camera folder is created");
    std::fs::write(node.join("index"), format!("{index}\n")).expect("index is written");
    std::fs::write(node.join("name"), format!("{name}\n")).expect("name is written");
}

#[test]
fn cameras_are_listed_once_in_order_with_readable_names() {
    let folder = std::env::temp_dir().join(format!("kwebbel-cameras-{}", std::process::id()));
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

#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

use kwebbel::running::{Launch, hand_over, listen};

struct Socket(PathBuf);

impl Socket {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("kwebbel-{name}-{}.sock", std::process::id()));
        std::fs::remove_file(&path).ok();
        Self(path)
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

fn launch(program: &str) -> Launch {
    Launch {
        program: program.to_string(),
        activation_token: "token".to_string(),
    }
}

#[test]
fn a_second_launch_shows_the_running_window() {
    let socket = Socket::new("second");
    assert!(!hand_over(&socket.0, &launch("build 1")));

    let (sender, launched) = channel();
    listen(&socket.0, "build 1".to_string(), move |token| {
        sender.send(token).expect("test is waiting");
    });

    assert!(hand_over(&socket.0, &launch("build 1")));
    let token = launched
        .recv_timeout(Duration::from_secs(2))
        .expect("the running window is told");
    assert_eq!(token, "token");
}

#[test]
fn another_build_opens_its_own_window() {
    let socket = Socket::new("other");
    let (sender, launched) = channel();
    listen(&socket.0, "build 1".to_string(), move |token| {
        sender.send(token).expect("test is waiting");
    });

    assert!(!hand_over(&socket.0, &launch("build 2")));
    assert!(launched.recv_timeout(Duration::from_millis(100)).is_err());
}

#[test]
fn a_socket_left_by_a_crash_is_replaced() {
    let socket = Socket::new("crash");
    drop(std::os::unix::net::UnixListener::bind(&socket.0).expect("socket is created"));
    assert!(!hand_over(&socket.0, &launch("build 1")));

    listen(&socket.0, "build 1".to_string(), |_| {});

    assert!(hand_over(&socket.0, &launch("build 1")));
}

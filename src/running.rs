use std::io::{self, BufRead, BufReader, Read, Write};
#[cfg(windows)]
use std::net::{SocketAddr, TcpListener as Listener, TcpStream as Stream};
#[cfg(unix)]
use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const ANSWER_WITHIN: Duration = Duration::from_millis(500);
#[cfg(windows)]
const CONNECT_WITHIN: Duration = Duration::from_millis(200);
const LONGEST_LINE: u64 = 4096;
const ACCEPTED: &[u8] = b"shown";

pub struct Launch {
    pub program: String,
    pub activation_token: String,
}

impl Launch {
    /**
     * @name current
     * @description Describes this process: which build it is, and the token that lets its window take the focus.
     *
     * @example
     * let launch = Launch::current();
     */
    pub fn current() -> Self {
        let path = std::env::current_exe().unwrap_or_default();
        let built = std::fs::metadata(&path)
            .and_then(|details| details.modified())
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_nanos());
        Self {
            program: format!("{} {built}", path.to_string_lossy()),
            activation_token: std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default(),
        }
    }
}

/**
 * @name socket_path
 * @description Where the running Kwebbol listens for a second launch, next to its messages. On Windows this file holds the local port.
 *
 * @example
 * let path = socket_path();
 */
pub fn socket_path() -> PathBuf {
    crate::db::data_dir().join("running.sock")
}

#[cfg(unix)]
fn connect(socket: &Path) -> io::Result<Stream> {
    Stream::connect(socket)
}

#[cfg(unix)]
fn bind(socket: &Path) -> io::Result<Listener> {
    Listener::bind(socket)
}

#[cfg(windows)]
fn connect(socket: &Path) -> io::Result<Stream> {
    let port: u16 = std::fs::read_to_string(socket)?.trim().parse().map_err(io::Error::other)?;
    Stream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), CONNECT_WITHIN)
}

#[cfg(windows)]
fn bind(socket: &Path) -> io::Result<Listener> {
    let listener = Listener::bind(("127.0.0.1", 0))?;
    std::fs::write(socket, listener.local_addr()?.port().to_string())?;
    Ok(listener)
}

/**
 * @name stop_listening
 * @description Forgets the local port on quitting, so the next start does not wait for it.
 *
 * @example
 * stop_listening(&socket_path());
 */
#[cfg(windows)]
pub fn stop_listening(socket: &Path) {
    std::fs::remove_file(socket).ok();
}

/**
 * @name hand_over
 * @description Asks the Kwebbol that is already running to show its window. Returns false when there is none, or when it is another build.
 *
 * @example
 * if hand_over(&socket_path(), &Launch::current()) { return; }
 */
pub fn hand_over(socket: &Path, launch: &Launch) -> bool {
    let ask = || {
        let mut stream = connect(socket).ok()?;
        stream.set_read_timeout(Some(ANSWER_WITHIN)).ok()?;
        stream.set_write_timeout(Some(ANSWER_WITHIN)).ok()?;
        writeln!(stream, "{}\n{}", launch.program, launch.activation_token).ok()?;
        let mut answer = Vec::new();
        stream.take(LONGEST_LINE).read_to_end(&mut answer).ok()?;
        Some(answer == ACCEPTED)
    };
    ask().unwrap_or(false)
}

/**
 * @name listen
 * @description Calls back with the activation token when the same build is launched again. Does nothing when another Kwebbol is listening.
 *
 * @example
 * listen(&socket_path(), Launch::current().program, |token| println!("{token}"));
 */
pub fn listen(socket: &Path, program: String, launched: impl Fn(String) + Send + 'static) {
    if connect(socket).is_ok() {
        return;
    }
    std::fs::remove_file(socket).ok();
    if let Some(folder) = socket.parent() {
        std::fs::create_dir_all(folder).ok();
    }
    let listener = match bind(socket) {
        Ok(listener) => listener,
        Err(error) => {
            log::warn!("a second launch will open its own window: {error}");
            return;
        }
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if let Some(token) = answer(stream, &program) {
                launched(token);
            }
        }
    });
}

fn answer(mut stream: Stream, program: &str) -> Option<String> {
    stream.set_read_timeout(Some(ANSWER_WITHIN)).ok()?;
    let mut lines = BufReader::new(stream.try_clone().ok()?.take(LONGEST_LINE)).lines();
    let asked = lines.next()?.ok()?;
    let token = lines.next()?.ok()?;
    if asked != program {
        return None;
    }
    stream.write_all(ACCEPTED).ok()?;
    Some(token)
}

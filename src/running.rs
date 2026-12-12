use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

const ANSWER_WITHIN: Duration = Duration::from_millis(500);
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
 * @description Where the running Kwebbel listens for a second launch, next to its messages.
 *
 * @example
 * let path = socket_path();
 */
pub fn socket_path() -> PathBuf {
    crate::db::data_dir().join("running.sock")
}

/**
 * @name hand_over
 * @description Asks the Kwebbel that is already running to show its window. Returns false when there is none, or when it is another build.
 *
 * @example
 * if hand_over(&socket_path(), &Launch::current()) { return; }
 */
pub fn hand_over(socket: &Path, launch: &Launch) -> bool {
    let ask = || {
        let mut stream = UnixStream::connect(socket).ok()?;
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
 * @description Calls back with the activation token when the same build is launched again. Does nothing when another Kwebbel is listening.
 *
 * @example
 * listen(&socket_path(), Launch::current().program, |token| println!("{token}"));
 */
pub fn listen(socket: &Path, program: String, launched: impl Fn(String) + Send + 'static) {
    if UnixStream::connect(socket).is_ok() {
        return;
    }
    std::fs::remove_file(socket).ok();
    if let Some(folder) = socket.parent() {
        std::fs::create_dir_all(folder).ok();
    }
    let listener = match UnixListener::bind(socket) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("a second launch will open its own window: {error}");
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

fn answer(mut stream: UnixStream, program: &str) -> Option<String> {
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

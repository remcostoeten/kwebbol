use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use log::{LevelFilter, Log, Metadata, Record};

const FILE_NAME: &str = "kwebbol.log";
const LARGEST_FILE: u64 = 1024 * 1024;
const LONGEST_LINE: usize = 500;
const HIDDEN_DIGITS: usize = 7;

static LOGGER: Logger = Logger {
    file: Mutex::new(None),
};

struct Logger {
    file: Mutex<Option<File>>,
}

impl Logger {
    fn write(&self, line: &str) {
        // eprintln panics when stderr is gone, and the crash hook logs through here.
        let _ = writeln!(io::stderr(), "{line}");
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let full = file
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .is_none_or(|metadata| metadata.len() >= LARGEST_FILE);
        if full {
            *file = open_log(&log_path()).ok();
        }
        if let Some(file) = file.as_mut() {
            let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
            let _ = writeln!(file, "{time} {line}");
        }
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= LevelFilter::Warn
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            let text = redact(&record.args().to_string());
            self.write(&format!("{} {}: {text}", record.level(), record.target()));
        }
    }

    fn flush(&self) {}
}

fn open_log(path: &Path) -> io::Result<File> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() >= LARGEST_FILE) {
        fs::rename(path, path.with_extension("log.old"))?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/**
 * @name log_path
 * @description The file that keeps warnings and errors, next to the message database.
 *
 * @example
 * let path = log_path();
 */
pub fn log_path() -> PathBuf {
    crate::folders::data_folder().join(FILE_NAME)
}

/**
 * @name redact
 * @description Hides long runs of digits, such as phone numbers, and cuts a line that is too long to keep.
 *
 * @example
 * assert_eq!(redact("no reply from 31612345678"), "no reply from …");
 */
pub fn redact(text: &str) -> String {
    let mut clean = String::new();
    let mut digits = String::new();
    for letter in text.chars().map(Some).chain([None]) {
        match letter {
            Some(digit) if digit.is_ascii_digit() => digits.push(digit),
            other => {
                if digits.len() >= HIDDEN_DIGITS {
                    clean.push('…');
                } else {
                    clean.push_str(&digits);
                }
                digits.clear();
                clean.extend(other);
            }
        }
    }
    match clean.char_indices().nth(LONGEST_LINE) {
        Some((end, _)) => format!("{}…", &clean[..end]),
        None => clean,
    }
}

/**
 * @name start
 * @description Keeps warnings, errors and the place of a crash in the log file, also those of the libraries.
 *
 * @example
 * start();
 */
pub(crate) fn start() {
    if log::set_logger(&LOGGER).is_err() {
        return;
    }
    log::set_max_level(LevelFilter::Warn);
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // The message of a panic can quote the text it failed on, so only the place is kept.
        if let Some(place) = panic.location() {
            let thread = std::thread::current();
            log::error!(
                "crashed at {place} on thread {}",
                thread.name().unwrap_or("without a name")
            );
        }
        report(panic);
    }));
}

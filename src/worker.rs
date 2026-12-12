use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use async_channel::Receiver;

type Job = Box<dyn FnOnce() + Send>;

/**
 * @name run_later
 * @description Runs a disk write on one background thread. Jobs finish in the order they were given.
 *
 * @example
 * run_later(move || save_to(&path, &settings));
 */
pub fn run_later(job: impl FnOnce() + Send + 'static) {
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (sender, receiver) = channel::<Job>();
        std::thread::spawn(move || {
            for job in receiver {
                job();
            }
        });
        sender
    });
    if let Err(unsent) = jobs.send(Box::new(job)) {
        (unsent.0)();
    }
}

/**
 * @name finished
 * @description Receives a value once every job given so far is done.
 *
 * @example
 * finished().recv().await.ok();
 */
pub fn finished() -> Receiver<()> {
    let (sender, receiver) = async_channel::bounded(1);
    run_later(move || {
        sender.try_send(()).ok();
    });
    receiver
}

use std::sync::atomic::{AtomicBool, Ordering};

use crate::settings::Settings;

static HIDE_READ: AtomicBool = AtomicBool::new(false);
static HIDE_ONLINE: AtomicBool = AtomicBool::new(false);
static HIDE_TYPING: AtomicBool = AtomicBool::new(false);
static KEEP_DELETED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plus {
    pub hide_read: bool,
    pub hide_online: bool,
    pub hide_typing: bool,
    pub keep_deleted: bool,
}

/**
 * @name follow
 * @description Makes the Plus switches of the settings the ones the WhatsApp thread uses from now on.
 *
 * @example
 * plus::follow(&settings);
 */
pub fn follow(settings: &Settings) {
    HIDE_READ.store(settings.hide_read_receipts, Ordering::Relaxed);
    HIDE_ONLINE.store(settings.hide_online, Ordering::Relaxed);
    HIDE_TYPING.store(settings.hide_typing, Ordering::Relaxed);
    KEEP_DELETED.store(settings.keep_deleted, Ordering::Relaxed);
}

/**
 * @name current
 * @description The Plus switches as they are now, readable from any thread.
 *
 * @example
 * if plus::current().hide_typing { return; }
 */
pub fn current() -> Plus {
    Plus {
        hide_read: HIDE_READ.load(Ordering::Relaxed),
        hide_online: HIDE_ONLINE.load(Ordering::Relaxed),
        hide_typing: HIDE_TYPING.load(Ordering::Relaxed),
        keep_deleted: KEEP_DELETED.load(Ordering::Relaxed),
    }
}

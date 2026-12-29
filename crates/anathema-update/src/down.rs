//! launchd tells every service with a SIGTERM that macOS is shut down or restarted in order. A power cut, a reset, a panic
//! and a hang send none. The updater only wants to know while a start is on trial (trial.rs): at any other time the signal
//! ends it at once.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

static CAME: AtomicBool = AtomicBool::new(false);

extern "C" fn came_in(_: libc::c_int) {
    CAME.store(true, SeqCst);
}

/// From here on the signal is only noted. Programs started meanwhile do not inherit that.
pub fn listen() {
    let act = came_in as extern "C" fn(libc::c_int);
    // SAFETY: a handler that only sets a flag
    unsafe { libc::signal(libc::SIGTERM, act as libc::sighandler_t) };
}

pub fn came() -> bool {
    CAME.load(SeqCst)
}

/// The signal ends this process again. True: it has come already, so launchd is waiting for that.
pub fn stop_listening() -> bool {
    // SAFETY: back to what every process begins with
    unsafe { libc::signal(libc::SIGTERM, libc::SIG_DFL) };
    came()
}

/// Sleeps for `d`, shorter when the signal comes.
pub fn nap(d: Duration) {
    let end = Instant::now() + d;
    while !came() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        // the signal ends this sleep, but it can come just before it, or to another thread
        // SAFETY: no descriptors
        unsafe { libc::poll(std::ptr::null_mut(), 0, left.as_millis().clamp(1, 500) as libc::c_int) };
    }
}

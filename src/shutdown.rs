//! Stops the plugin's own background threads while `win.xpl` is still
//! loaded. Left running, they keep executing unloaded code after
//! `DLL_PROCESS_DETACH` and X-Plane crashes in `win.xpl_unloaded`; joined
//! from a TLS destructor instead, they deadlock under the loader lock
//! (issue #87).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

static STOPPING: AtomicBool = AtomicBool::new(false);
static THREADS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// How long a slice of a long sleep is, so a stop is noticed quickly.
const SLICE: Duration = Duration::from_millis(50);

/// True once `begin` ran: every registered loop breaks at its next check.
pub fn stopping() -> bool {
    STOPPING.load(Ordering::Relaxed)
}

/// From `XPluginDisable`, before the rest of the teardown.
pub fn begin() {
    STOPPING.store(true, Ordering::Relaxed);
}

/// Called from a test or a second enable: lets the threads run again.
#[cfg(test)]
pub fn reset() {
    STOPPING.store(false, Ordering::Relaxed);
}

/// Hands a thread over to be joined by `join_all`.
pub fn register(handle: JoinHandle<()>) {
    if let Ok(mut t) = THREADS.lock() {
        t.push(handle);
    }
}

/// Sleeps in slices, returning false as soon as a stop is asked for.
pub fn sleep(total: Duration) -> bool {
    let until = Instant::now() + total;
    while Instant::now() < until {
        if stopping() {
            return false;
        }
        std::thread::sleep(SLICE.min(until.saturating_duration_since(Instant::now())).max(Duration::from_millis(1)));
    }
    !stopping()
}

/// From `XPluginDisable`, at the end: waits out the registered threads,
/// then gives up on whatever is still running rather than block the quit.
pub fn join_all(budget: Duration) {
    let Ok(mut threads) = THREADS.lock() else { return };
    let until = Instant::now() + budget;
    let mut left = Vec::new();
    for handle in threads.drain(..) {
        while !handle.is_finished() && Instant::now() < until {
            std::thread::sleep(SLICE);
        }
        if handle.is_finished() {
            let _ = handle.join();
        } else {
            left.push(handle.thread().name().unwrap_or("unnamed").to_string());
            drop(handle);
        }
    }
    if !left.is_empty() {
        crate::log(&format!("shutdown: {} background thread(s) did not stop in time: {}", left.len(), left.join(", ")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registered_thread_is_joined_and_sleep_gives_up_on_a_stop() {
        reset();
        let worker = std::thread::Builder::new().name("shutdown test".into()).spawn(|| while sleep(Duration::from_secs(30)) {}).expect("spawn");
        register(worker);
        begin();
        join_all(Duration::from_secs(5));
        assert!(THREADS.lock().expect("threads").is_empty());
        reset();
    }
}

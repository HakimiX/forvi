//! Run blocking work on a detached thread with a deadline.
//!
//! `std::thread::scope` must join every thread, so it cannot abandon a call
//! blocked in `stat`, `open` or `connect`. Here a late closure is abandoned:
//! its result is discarded and [`abandoned`] counts it until it finishes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Instant;

static ABANDONED: AtomicUsize = AtomicUsize::new(0);

/// Number of abandoned closures that are still running.
pub fn abandoned() -> usize {
    ABANDONED.load(Ordering::SeqCst)
}

#[derive(Default)]
struct State {
    done: bool,
    abandoned: bool,
}

/// Handle to work started with [`spawn`].
pub struct Pending<T> {
    rx: Option<mpsc::Receiver<T>>,
    state: Arc<Mutex<State>>,
}

/// Start `f` on a new detached thread.
pub fn spawn<T, F>(f: F) -> Pending<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel(1);
    let state = Arc::new(Mutex::new(State::default()));
    let worker_state = Arc::clone(&state);
    let spawned = thread::Builder::new()
        .name("forvi-collector".into())
        .spawn(move || {
            let value = f();
            let mut st = worker_state.lock().unwrap_or_else(|e| e.into_inner());
            st.done = true;
            if st.abandoned {
                ABANDONED.fetch_sub(1, Ordering::SeqCst);
            }
            drop(st);
            let _ = tx.send(value);
        });
    Pending {
        rx: spawned.is_ok().then_some(rx),
        state,
    }
}

impl<T> Pending<T> {
    /// Wait until `deadline`. Returns `None` if the work did not finish (or
    /// panicked) in time; late work is abandoned and counted.
    pub fn wait(self, deadline: Instant) -> Option<T> {
        let rx = self.rx?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(v) => Some(v),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.done {
                    drop(st);
                    // Finished between the timeout and the lock.
                    return rx.recv().ok();
                }
                st.abandoned = true;
                ABANDONED.fetch_add(1, Ordering::SeqCst);
                None
            }
        }
    }
}

/// Run `f` on a detached thread and wait until `deadline`.
pub fn run<T, F>(deadline: Instant, f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    spawn(f).wait(deadline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn returns_value_before_deadline() {
        assert_eq!(run(Instant::now() + Duration::from_secs(1), || 7), Some(7));
    }

    #[test]
    fn abandons_late_work_and_counts_it() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let before = abandoned();
        let start = Instant::now();
        let r = run(Instant::now() + Duration::from_millis(50), move || {
            let _ = release_rx.recv();
            1
        });
        assert_eq!(r, None);
        assert!(start.elapsed() < Duration::from_millis(500));
        assert!(abandoned() > before);
        release_tx.send(()).unwrap();
        let wait = Instant::now();
        while abandoned() > before && wait.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(abandoned(), before);
    }

    #[test]
    fn panic_is_none() {
        let r: Option<u8> = run(Instant::now() + Duration::from_secs(1), || panic!("boom"));
        assert_eq!(r, None);
    }
}

//! What time it is, for everything that moves.
//!
//! It is the real time, except when a script drives the window with a scripted engine: then it goes
//! on only when the script says so, and a picture of a moment is the same on every computer.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// Time since Pond started.
pub type Moment = Duration;

thread_local! {
    static STARTED: Instant = Instant::now();
    static STEPPED: Cell<Option<Duration>> = const { Cell::new(None) };
}

pub fn now() -> Moment {
    STEPPED
        .get()
        .unwrap_or_else(|| STARTED.with(Instant::elapsed))
}

/// From here on time stands still, except for [`step`].
#[cfg(any(test, feature = "pictures"))]
pub fn stop() {
    STEPPED.set(Some(now()));
}

/// Lets `by` pass, if time was stopped.
#[cfg(any(test, feature = "pictures"))]
pub fn step(by: Duration) {
    if let Some(at) = STEPPED.get() {
        STEPPED.set(Some(at + by));
    }
}

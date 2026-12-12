//! A monotonic clock shared by the engine and the render thread, so a
//! transition started by the engine is timed the same way when it is drawn,
//! and the local time of day for the clock and countdowns to a time.

use std::sync::OnceLock;
use std::time::Instant;

fn origin() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

/// Milliseconds since the first call in this process.
pub fn now_ms() -> u64 {
    u64::try_from(origin().elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Milliseconds since local midnight, in the Mac's time zone.
pub fn wall_ms() -> u64 {
    let t = jiff::ZonedDateTime::now().time();
    let seconds = (u64::from(t.hour().unsigned_abs()) * 60 + u64::from(t.minute().unsigned_abs()))
        * 60
        + u64::from(t.second().unsigned_abs());
    seconds * 1000 + u64::from(t.millisecond().unsigned_abs())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_wall_clock_is_within_a_day() {
        assert!(super::wall_ms() < crate::timers::DAY_MS);
    }
}

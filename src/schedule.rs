//! When the library looks for new chapters by itself.

use serde::{Deserialize, Serialize};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

/// How often new chapters are looked for without being asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Schedule {
    #[default]
    Off,
    /// Every so many hours.
    Every(u32),
    /// Once a day, at so many minutes after midnight, here.
    Daily(u32),
}

/// Whether it is time to look, at `now` having last looked at `last`, both in milliseconds since
/// 1970, with the clock here `offset` milliseconds ahead of UTC. A time missed while the app was
/// shut counts once it is started.
pub fn due(schedule: Schedule, last: i64, now: i64, offset: i64) -> bool {
    match schedule {
        Schedule::Off => false,
        Schedule::Every(hours) => now - last >= i64::from(hours.max(1)) * HOUR,
        Schedule::Daily(minutes) => {
            // The last time it came round, here, and then in UTC.
            let here = now + offset;
            let mut at = here.div_euclid(DAY) * DAY + i64::from(minutes) * 60_000;
            if at > here {
                at -= DAY;
            }
            at - offset > last
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_is_due_on_schedule() {
        let noon = 20_000 * DAY + 12 * HOUR;
        assert!(!due(Schedule::Off, 0, noon, 0));
        // Every 12 hours.
        assert!(!due(Schedule::Every(12), noon - 11 * HOUR, noon, 0));
        assert!(due(Schedule::Every(12), noon - 12 * HOUR, noon, 0));
        // Daily at 12:00, here 2 hours ahead of UTC, so 10:00 UTC.
        let ten_utc = 20_000 * DAY + 10 * HOUR;
        let at_noon = Schedule::Daily(12 * 60);
        assert!(!due(at_noon, ten_utc - HOUR, ten_utc - 1, 2 * HOUR));
        assert!(due(at_noon, ten_utc - HOUR, ten_utc, 2 * HOUR));
        // Looked just after, not again until tomorrow.
        assert!(!due(at_noon, ten_utc + 1, ten_utc + 20 * HOUR, 2 * HOUR));
        assert!(due(at_noon, ten_utc + 1, ten_utc + DAY, 2 * HOUR));
        // Shut at the time, it looks once started.
        assert!(due(
            at_noon,
            ten_utc - 3 * DAY,
            ten_utc + 5 * HOUR,
            2 * HOUR
        ));
        // Before midnight here, the time today has not come.
        let early = Schedule::Daily(23 * 60);
        assert!(!due(early, ten_utc - HOUR, ten_utc, 2 * HOUR));
    }
}

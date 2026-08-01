//! Auto-reconnect backoff policy, shared by the GUI session poller and the
//! `binate direct` CLI loop (gh #183).
//!
//! Only the *policy* lives here. The two callers do genuinely different things
//! on success — the GUI swaps the reopened port into the live session registry
//! and restarts the reader; the CLI replaces its own holder — so the loops stay
//! where their side effects are, and this module keeps the part that must not
//! drift between them.
//!
//! The schedule matches the legacy SwiftUI app: `min(2^(attempt-1), 10)`
//! seconds, so 1, 2, 4, 8, then 10 forever. Fast enough that a USB
//! re-enumeration is picked up almost immediately, slow enough that a device
//! left unplugged overnight isn't hammered.

use std::time::Duration;

/// Longest a single wait between attempts may be.
pub const MAX_BACKOFF: Duration = Duration::from_secs(10);

/// How long to wait *before* the given attempt. `attempt` is 1-based; anything
/// lower is treated as the first attempt rather than panicking, since it comes
/// from a running counter.
pub fn backoff_delay(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(16); // 2^16 s already clamps
    let secs = 1u64 << exponent;
    Duration::from_secs(secs).min(MAX_BACKOFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_backoff_doubles_then_caps() {
        assert_eq!(backoff_delay(1), Duration::from_secs(1));
        assert_eq!(backoff_delay(2), Duration::from_secs(2));
        assert_eq!(backoff_delay(3), Duration::from_secs(4));
        assert_eq!(backoff_delay(4), Duration::from_secs(8));
        // Capped from here on.
        assert_eq!(backoff_delay(5), MAX_BACKOFF);
        assert_eq!(backoff_delay(6), MAX_BACKOFF);
    }

    /// A device left unplugged runs the counter up indefinitely; the shift must
    /// not overflow and the delay must stay capped.
    #[test]
    fn test_backoff_saturates_for_large_attempts() {
        assert_eq!(backoff_delay(100), MAX_BACKOFF);
        assert_eq!(backoff_delay(u32::MAX), MAX_BACKOFF);
    }

    /// The counter is 1-based, but never trust a running counter not to be 0.
    #[test]
    fn test_backoff_treats_zero_as_first_attempt() {
        assert_eq!(backoff_delay(0), Duration::from_secs(1));
    }
}

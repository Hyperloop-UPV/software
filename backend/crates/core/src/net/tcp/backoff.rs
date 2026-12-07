//! Waits between connection attempts to one board.
//!
//! The wait doubles after every failed attempt, up to a ceiling, and retries
//! never stop. The supervisor keeps one `Backoff` per board across sessions:
//! only a session that lasted at least the longest wait starts it over.

use std::time::Duration;

/// How long to wait between reconnection attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    // The bounded initial interval, restored after a session that lasted.
    initial: u64,
    // The next wait in milliseconds, always bounded by max.
    next: u64,
    // The ceiling the doubling stops at. Retries are unlimited: a board
    // that is not up yet is the normal state before a test, not an
    // error to give up on.
    max: u64,
}

impl Backoff {
    /// Creates an exponential backoff with millisecond intervals.
    ///
    /// The first interval is `initial.min(max)`. A zero initial interval or
    /// maximum produces zero intervals throughout, with no deliberate retry delay.
    pub fn new(initial: u64, max: u64) -> Self {
        Self {
            initial: initial.min(max),
            next: initial.min(max),
            max,
        }
    }

    /// Returns the next interval, doubling subsequent intervals up to the maximum.
    ///
    /// Saturating arithmetic allows unlimited attempts without overflow. Once
    /// reached, the maximum is returned on every subsequent call until [`Self::reset`].
    pub(super) fn get_interval(&mut self) -> Duration {
        let interval = Duration::from_millis(self.next);
        self.next = self.next.saturating_mul(2).min(self.max);
        interval
    }

    /// Restores the first interval without changing the configured maximum.
    /// Repeated resets are harmless and do not consume an interval.
    pub(super) fn reset(&mut self) {
        self.next = self.initial;
    }

    /// Restores the first interval after a session that lasted at least the
    /// longest wait. A shorter session keeps the backoff growing, so a board
    /// that accepts and drops every connection at once is retried more and
    /// more slowly instead of at the initial pace forever.
    pub(super) fn reset_after(&mut self, session: Duration) {
        if session >= Duration::from_millis(self.max) {
            self.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_in_milliseconds_and_stays_at_the_cap() {
        // A non-power-of-two cap must be reached without rounding or wrapping.
        let mut backoff = Backoff::new(100, 700);
        for expected in [100, 200, 400, 700] {
            assert_eq!(backoff.get_interval(), Duration::from_millis(expected));
        }
        // Staying capped must not leave an ever-growing exponent or counter.
        for _ in 0..10_000 {
            assert_eq!(backoff.get_interval(), Duration::from_millis(700));
        }
    }

    #[test]
    fn backoff_bounds_the_first_interval() {
        // Equal and excessive initial values both start at the configured cap.
        for initial in [700, 701, u64::MAX] {
            let mut backoff = Backoff::new(initial, 700);
            for _ in 0..100 {
                assert_eq!(backoff.get_interval(), Duration::from_millis(700));
            }
        }
    }

    #[test]
    fn backoff_preserves_zero_intervals_without_overflow() {
        // Preserve zero-valued configuration, including after the old exponent
        // calculation would overflow even with an initial interval of zero.
        for (initial, max) in [(0, 0), (0, 700), (0, u64::MAX), (100, 0)] {
            let mut backoff = Backoff::new(initial, max);
            for _ in 0..1_000 {
                assert_eq!(backoff.get_interval(), Duration::ZERO);
            }
        }
    }

    #[test]
    fn backoff_saturates_before_applying_a_large_cap() {
        // Doubling the initial interval exceeds u64::MAX, but a lower cap must
        // still win over saturation. Also cover the largest representable cap.
        let initial = u64::MAX / 2 + 1;
        for max in [u64::MAX - 1, u64::MAX] {
            let mut backoff = Backoff::new(initial, max);
            assert_eq!(backoff.get_interval(), Duration::from_millis(initial));
            for _ in 0..100 {
                assert_eq!(backoff.get_interval(), Duration::from_millis(max));
            }
        }
    }

    #[test]
    fn backoff_reaches_the_largest_cap_from_one() {
        // Exercise every representable power of two before saturation; merely
        // capping the attempt counter would incorrectly stop at 2^63.
        let mut backoff = Backoff::new(1, u64::MAX);
        for exponent in 0..64 {
            assert_eq!(
                backoff.get_interval(),
                Duration::from_millis(1u64 << exponent)
            );
        }
        for _ in 0..100 {
            assert_eq!(backoff.get_interval(), Duration::from_millis(u64::MAX));
        }
    }

    #[test]
    fn only_a_session_that_outlasts_the_longest_wait_restarts_the_backoff() {
        let mut backoff = Backoff::new(100, 700);
        backoff.get_interval();
        backoff.reset_after(Duration::from_millis(699));
        assert_eq!(backoff.get_interval(), Duration::from_millis(200));
        backoff.reset_after(Duration::from_millis(700));
        assert_eq!(backoff.get_interval(), Duration::from_millis(100));
    }

    #[test]
    fn backoff_reset_restarts_growth_even_after_reaching_the_cap() {
        let mut backoff = Backoff::new(100, 700);
        // Reset before the first wait, during growth and at the cap. None of
        // these operations should consume the initial interval or change max.
        for consumed in [0, 2, 20] {
            backoff.reset();
            for _ in 0..consumed {
                backoff.get_interval();
            }
            backoff.reset();
            backoff.reset();
            for expected in [100, 200, 400, 700, 700] {
                assert_eq!(backoff.get_interval(), Duration::from_millis(expected));
            }
        }
    }

    #[test]
    fn backoff_reset_preserves_bounded_zero_and_extreme_initial_intervals() {
        // Reset retains the constructor's clamping and zero semantics, without
        // reintroducing overflow when an extreme sequence grows again.
        for (initial, max) in [
            (0, 0),
            (0, u64::MAX),
            (100, 0),
            (900, 700),
            (u64::MAX / 2 + 1, u64::MAX),
            (u64::MAX, u64::MAX),
        ] {
            let mut backoff = Backoff::new(initial, max);
            for _ in 0..100 {
                backoff.get_interval();
            }
            backoff.reset();
            assert_eq!(
                backoff.get_interval(),
                Duration::from_millis(initial.min(max))
            );
            assert_eq!(
                backoff.get_interval(),
                Duration::from_millis(initial.min(max).saturating_mul(2).min(max))
            );
        }
    }
}

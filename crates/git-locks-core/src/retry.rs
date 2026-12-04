//! Time and retry pacing for publication.
//!
//! The Bash reference sleeps a flat 10 ms after a lost publication and 20 ms
//! between busy-lock attempts. [`Backoff`] paces both under a bound on
//! attempts, on total elapsed time and on an optional caller deadline: the
//! replan loop with jittered exponential backoff ([`RetryPolicy::REPLAN`]),
//! which keeps contending publishers out of lockstep, and the busy-lock retry
//! with the reference's flat pauses ([`RetryPolicy::LOCK_BUSY`]), which the
//! reservation-lifecycle decision fixes. Every duration is measured on a
//! [`Clock`], so tests drive it with a fake clock instead of real elapsed time.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A monotonic clock that can also pause the calling thread.
pub trait Clock: Send + Sync {
    /// The current instant on this clock.
    fn now(&self) -> Instant;
    /// Pause the calling thread for `duration` on this clock.
    fn sleep(&self, duration: Duration);
}

/// The process's monotonic clock and real sleeps.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// A source of uniformly distributed 64-bit values for jitter.
pub trait Random {
    /// The next value.
    fn next_u64(&mut self) -> u64;
}

/// The `SplitMix64` generator: small, seedable, and good enough for jitter.
/// It is not a cryptographic generator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    /// A generator that yields the same sequence for the same `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// A generator seeded from the standard library's per-process random hash
    /// keys and a process-wide counter, so that two generators made in one
    /// process, or in two processes, yield different sequences.
    #[must_use]
    pub fn from_entropy() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let count = NEXT.fetch_add(1, Ordering::Relaxed);
        Self(RandomState::new().hash_one((count, std::process::id())))
    }
}

impl Random for SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// The bounds of one retry loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// The most attempts, counting the first; `1` never retries.
    pub attempts: u32,
    /// The shortest pause between attempts.
    pub min: Duration,
    /// The longest pause between attempts; a value below `min` counts as `min`.
    pub max: Duration,
    /// No pause ends later than this long after the loop started.
    pub total: Duration,
}

impl RetryPolicy {
    /// The busy ref lock retry of one publication candidate: six attempts
    /// with five flat 20 ms pauses, as the Bash `transact` makes them and the
    /// reservation-lifecycle decision (git-stunts/locks#138) requires, and no
    /// pause ending more than one second after the first attempt.
    pub const LOCK_BUSY: Self = Self {
        attempts: 6,
        min: Duration::from_millis(20),
        max: Duration::from_millis(20),
        total: Duration::from_secs(1),
    };

    /// The replan loop of every writer ([`crate::commit`]): 200 attempts, as
    /// `RETRIES` in the Bash reference's `commit_claims`, with jittered pauses
    /// of 5 to 20 ms in place of its flat 10 ms. Like `commit_claims`, it has
    /// no time bound: the total is unbounded, so only the attempts end it.
    pub const REPLAN: Self = Self {
        attempts: 200,
        min: Duration::from_millis(5),
        max: Duration::from_millis(20),
        total: Duration::MAX,
    };
}

/// The pauses of one retry loop under a [`RetryPolicy`].
///
/// Before retry `n` (counting from zero) the pause is drawn uniformly from
/// `[max(min, c / 2), c]` where `c = min(max, min * 2^(n + 1))`: the window
/// doubles from `[min, 2 * min]` until it reaches `[max / 2, max]`. Whenever
/// `min` is nonzero and `max` exceeds it, the window keeps a jitter range, so
/// losers of one contention do not retry in lockstep. With `max <= min` every
/// pause is exactly `min`, and with a zero `min` every pause is zero. A pause
/// never ends after the policy's total bound, nor at or after the caller's
/// deadline; the loop stops instead.
#[derive(Clone, Debug)]
pub struct Backoff<R> {
    policy: RetryPolicy,
    random: R,
    started: Instant,
    retries: u32,
}

impl<R: Random> Backoff<R> {
    /// A loop whose first attempt starts at `started`.
    #[must_use]
    pub const fn new(policy: RetryPolicy, random: R, started: Instant) -> Self {
        Self {
            policy,
            random,
            started,
            retries: 0,
        }
    }

    /// The pause window `[lower, upper]` before retry `retry`.
    #[must_use]
    pub fn window(&self, retry: u32) -> (Duration, Duration) {
        let min = self.policy.min;
        let max = self.policy.max.max(min);
        // Double `min` once per step, `retry + 1` times, capped at `max`; the
        // value stops changing once it is zero or capped, so the loop ends early.
        let mut upper = min.min(max);
        for _ in 0..=retry {
            let next = upper.saturating_mul(2).min(max);
            if next == upper {
                break;
            }
            upper = next;
        }
        ((upper / 2).max(min), upper)
    }

    /// The pause before the next attempt, after an attempt failed at `now`,
    /// or `None` when the loop must stop: the attempts are used up, or the
    /// pause would end after the total bound, or at or after `deadline` (no
    /// attempt can start at the deadline).
    pub fn next_delay(&mut self, now: Instant, deadline: Option<Instant>) -> Option<Duration> {
        if self.retries.saturating_add(1) >= self.policy.attempts {
            return None;
        }
        let (lower, upper) = self.window(self.retries);
        let span = u64::try_from(upper.saturating_sub(lower).as_nanos()).unwrap_or(u64::MAX);
        let offset = match span.checked_add(1) {
            Some(range) => self.random.next_u64() % range,
            None => self.random.next_u64(),
        };
        let delay = lower.saturating_add(Duration::from_nanos(offset));
        let ends = now.checked_add(delay)?;
        // A total too large to represent as an instant bounds nothing.
        let limit = self.started.checked_add(self.policy.total);
        if limit.is_some_and(|limit| ends > limit)
            || deadline.is_some_and(|deadline| ends >= deadline)
        {
            return None;
        }
        self.retries += 1;
        Some(delay)
    }

    /// How many pauses this loop has granted.
    #[must_use]
    pub const fn retries(&self) -> u32 {
        self.retries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLICY: RetryPolicy = RetryPolicy {
        attempts: 8,
        min: Duration::from_millis(10),
        max: Duration::from_millis(100),
        total: Duration::from_mins(1),
    };

    #[test]
    fn seeded_delays_grow_cap_and_stay_in_their_jitter_windows() {
        let start = Instant::now();
        let mut backoff = Backoff::new(POLICY, SplitMix64::new(7), start);
        let mut now = start;
        let mut delays = Vec::new();
        while let Some(delay) = backoff.next_delay(now, None) {
            now += delay;
            delays.push(delay);
        }
        // Eight attempts allow seven pauses.
        assert_eq!(delays.len(), 7);
        let windows: Vec<(u64, u64)> = (0..7)
            .map(|retry| {
                let (lower, upper) = backoff.window(retry);
                (
                    u64::try_from(lower.as_millis()).expect("ms"),
                    u64::try_from(upper.as_millis()).expect("ms"),
                )
            })
            .collect();
        assert_eq!(
            windows,
            [
                (10, 20),
                (20, 40),
                (40, 80),
                (50, 100),
                (50, 100),
                (50, 100),
                (50, 100)
            ]
        );
        for (retry, delay) in delays.iter().enumerate() {
            let (lower, upper) = backoff.window(u32::try_from(retry).expect("retry"));
            assert!(lower <= *delay && *delay <= upper, "{retry}: {delay:?}");
        }
        // The same seed yields the same sequence; another seed differs.
        let replay: Vec<Duration> = {
            let mut again = Backoff::new(POLICY, SplitMix64::new(7), start);
            let mut now = start;
            std::iter::from_fn(|| {
                let delay = again.next_delay(now, None)?;
                now += delay;
                Some(delay)
            })
            .collect()
        };
        assert_eq!(replay, delays);
        let mut other = Backoff::new(POLICY, SplitMix64::new(8), start);
        assert_ne!(other.next_delay(start, None), Some(delays[0]));
    }

    /// A busy ref lock is retried six times in all with five flat 20 ms
    /// pauses, as `transact` does and the reservation-lifecycle decision
    /// (git-stunts/locks#138) requires.
    #[test]
    fn a_busy_lock_pauses_five_times_for_exactly_twenty_milliseconds() {
        let start = Instant::now();
        for seed in [0, 1, u64::MAX] {
            let mut backoff = Backoff::new(RetryPolicy::LOCK_BUSY, SplitMix64::new(seed), start);
            let mut now = start;
            let mut delays = Vec::new();
            while let Some(delay) = backoff.next_delay(now, None) {
                now += delay;
                delays.push(delay);
            }
            assert_eq!(delays, [Duration::from_millis(20); 5], "seed {seed}");
        }
    }

    #[test]
    fn jitter_covers_each_window() {
        let start = Instant::now();
        let mut random = SplitMix64::new(1);
        let mut lows = 0;
        let mut highs = 0;
        for _ in 0..1000 {
            let seed = random.next_u64();
            let mut backoff = Backoff::new(POLICY, SplitMix64::new(seed), start);
            let delay = backoff.next_delay(start, None).expect("first pause");
            assert!(Duration::from_millis(10) <= delay && delay <= Duration::from_millis(20));
            if delay < Duration::from_millis(12) {
                lows += 1;
            }
            if delay > Duration::from_millis(18) {
                highs += 1;
            }
        }
        // Each fifth of the window draws about 200 of 1000; far from 0.
        assert!(lows > 100 && highs > 100, "{lows} {highs}");
    }

    #[test]
    fn total_bound_and_deadline_stop_the_loop_instead_of_waiting_past_them() {
        let start = Instant::now();
        let tight = RetryPolicy {
            total: Duration::from_millis(50),
            ..POLICY
        };
        let mut backoff = Backoff::new(tight, SplitMix64::new(3), start);
        let mut now = start;
        while let Some(delay) = backoff.next_delay(now, None) {
            now += delay;
            assert!(now <= start + Duration::from_millis(50));
        }
        assert!(backoff.retries() < 7);

        let deadline = start + Duration::from_millis(15);
        let mut backoff = Backoff::new(POLICY, SplitMix64::new(3), start);
        let mut now = start;
        while let Some(delay) = backoff.next_delay(now, Some(deadline)) {
            now += delay;
            assert!(now < deadline);
        }
        let mut late = Backoff::new(POLICY, SplitMix64::new(3), start);
        assert_eq!(late.next_delay(start, Some(start)), None);

        // A pause that would end exactly at the deadline is refused: no
        // attempt could start after it.
        let flat = RetryPolicy {
            min: Duration::from_millis(20),
            max: Duration::from_millis(20),
            ..POLICY
        };
        let at = start + Duration::from_millis(20);
        let mut exact = Backoff::new(flat, SplitMix64::new(3), start);
        assert_eq!(exact.next_delay(start, Some(at)), None);
        let mut room = Backoff::new(flat, SplitMix64::new(3), start);
        assert_eq!(
            room.next_delay(start, Some(at + Duration::from_nanos(1))),
            Some(Duration::from_millis(20))
        );
    }

    #[test]
    fn a_zero_minimum_pauses_for_zero_on_every_retry() {
        let start = Instant::now();
        let zero = RetryPolicy {
            min: Duration::ZERO,
            ..POLICY
        };
        let mut backoff = Backoff::new(zero, SplitMix64::new(9), start);
        for retry in 0..7 {
            assert_eq!(backoff.window(retry), (Duration::ZERO, Duration::ZERO));
            assert_eq!(backoff.next_delay(start, None), Some(Duration::ZERO));
        }
        assert_eq!(backoff.next_delay(start, None), None);
    }

    /// The window follows its formula past the point where `2^(n + 1)` no
    /// longer fits in a `u32`.
    #[test]
    fn the_window_formula_holds_for_late_retries() {
        let start = Instant::now();
        let many = RetryPolicy {
            attempts: 40,
            min: Duration::ZERO,
            ..POLICY
        };
        let backoff = Backoff::new(many, SplitMix64::new(9), start);
        for retry in [30, 31, 32, 38, u32::MAX] {
            assert_eq!(backoff.window(retry), (Duration::ZERO, Duration::ZERO));
        }
        let tiny = RetryPolicy {
            attempts: 40,
            min: Duration::from_nanos(1),
            max: Duration::from_hours(1),
            ..POLICY
        };
        let backoff = Backoff::new(tiny, SplitMix64::new(9), start);
        let grown = Duration::from_nanos(1 << 32);
        assert_eq!(backoff.window(31), (grown / 2, grown));
        assert_eq!(
            backoff.window(u32::MAX),
            (Duration::from_hours(1) / 2, Duration::from_hours(1))
        );
    }

    #[test]
    fn an_unbounded_total_still_allows_every_attempt() {
        let start = Instant::now();
        let unbounded = RetryPolicy {
            attempts: 3,
            total: Duration::MAX,
            ..POLICY
        };
        let mut backoff = Backoff::new(unbounded, SplitMix64::new(5), start);
        assert!(backoff.next_delay(start, None).is_some());
        assert!(backoff.next_delay(start, None).is_some());
        assert_eq!(backoff.next_delay(start, None), None);
    }

    #[test]
    fn one_attempt_never_pauses_and_max_below_min_counts_as_min() {
        let start = Instant::now();
        let once = RetryPolicy {
            attempts: 1,
            ..POLICY
        };
        assert_eq!(
            Backoff::new(once, SplitMix64::new(0), start).next_delay(start, None),
            None
        );
        let flat = RetryPolicy {
            min: Duration::from_millis(20),
            max: Duration::from_millis(5),
            ..POLICY
        };
        let mut backoff = Backoff::new(flat, SplitMix64::new(0), start);
        assert_eq!(
            backoff.next_delay(start, None),
            Some(Duration::from_millis(20))
        );
    }
}

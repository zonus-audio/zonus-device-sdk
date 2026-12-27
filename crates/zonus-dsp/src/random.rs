//! A 48-bit linear congruential generator, with the constants published for `java.util.Random`:
//! each draw takes the state to `state * 0x5DEECE66D + 11`, modulo 2^48, and reads the state's top
//! 32 bits. Small, fast and repeatable from its seed; not for anything that must be unpredictable.
//!
//! Unlike Java's, the seed is the state as given, not scrambled first.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MULTIPLIER: u64 = 0x5_DEEC_E66D;
const INCREMENT: u64 = 11;
/// Keeps a state modulo 2^48.
const STATE_MASK: u64 = (1 << 48) - 1;
/// 2^32, the number of values a draw can take.
const DRAWS: f64 = 4_294_967_296.0;
/// The largest `f32` below 1.
const BELOW_ONE: f32 = 1.0 - f32::EPSILON / 2.0;

/// The generator. The same seed gives the same sequence on every target.
#[derive(Clone, Copy, Debug)]
pub struct Lcg48 {
    state: u64,
}

impl Lcg48 {
    /// A generator that starts from `seed` as it is (its low 48 bits; the rest never matter).
    pub const fn new(seed: i64) -> Self {
        Self {
            state: seed as u64 & STATE_MASK,
        }
    }

    /// A generator seeded by the clock, a different one at each call even within one tick of it.
    pub fn seeded_by_clock() -> Self {
        static CALLS: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() as u64);
        // An odd multiplier spreads consecutive calls over the whole state.
        let call = CALLS
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
        Self::new((nanos ^ call) as i64)
    }

    /// The next 32 random bits.
    fn draw(&mut self) -> u32 {
        self.state = self.state.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT) & STATE_MASK;
        (self.state >> 16) as u32
    }

    /// Any `i32`.
    pub fn next_int(&mut self) -> i32 {
        self.draw() as i32
    }

    /// A whole number in `0..max`; `max` must be above 0.
    pub fn next_int_below(&mut self, max: i32) -> i32 {
        debug_assert!(max > 0, "an empty range has no number to draw");
        ((u64::from(self.draw()) * max as u64) >> 32) as i32
    }

    /// A number in `0.0..1.0`.
    pub fn next_float(&mut self) -> f32 {
        // The largest draws are nearer to 1 than to any `f32` below it, and would round up to it.
        ((f64::from(self.draw()) / DRAWS) as f32).min(BELOW_ONE)
    }

    /// A number in `0.0..1.0`, in steps of 2^-32.
    pub fn next_double(&mut self) -> f64 {
        f64::from(self.draw()) / DRAWS
    }

    /// True or false, evenly.
    pub fn next_bool(&mut self) -> bool {
        self.draw() & (1 << 30) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A generator whose next draw is `bits`: the step undone with the multiplier's inverse.
    fn about_to_draw(bits: u32) -> Lcg48 {
        // Newton's iteration doubles the correct low bits each time, from 3 to beyond 48.
        let mut inverse = MULTIPLIER;
        for _ in 0..5 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(MULTIPLIER.wrapping_mul(inverse)));
        }
        let after = u64::from(bits) << 16;
        Lcg48::new(after.wrapping_sub(INCREMENT).wrapping_mul(inverse) as i64)
    }

    #[test]
    fn a_float_stays_below_one_at_the_largest_draws() {
        // From 2^32 - 128 up, a draw over 2^32 rounds to 1.0 in f32.
        for bits in [u32::MAX, u32::MAX - 1, u32::MAX - 127] {
            assert_eq!(about_to_draw(bits).next_int(), bits as i32);
            assert_eq!(about_to_draw(bits).next_float(), BELOW_ONE);
        }
        assert_eq!(BELOW_ONE.next_up(), 1.0);
    }

    #[test]
    fn every_other_float_is_the_draw_over_two_to_the_32() {
        for bits in [0, 1, 0x8000_0000, 0xFFFF_FE80, 0xFFFF_FF00, u32::MAX - 128] {
            let expected = (f64::from(bits) / DRAWS) as f32;
            assert!(expected < 1.0);
            assert_eq!(about_to_draw(bits).next_float(), expected);
        }
    }

    #[test]
    fn a_seed_gives_the_published_recurrence() {
        // From 0 the states are 11, then 11 * 0x5DEECE66D + 11 = 0x40942DE6BA.
        let mut r = Lcg48::new(0);
        assert_eq!(r.next_int(), 0);
        assert_eq!(r.next_int(), 0x40_942D);
    }

    #[test]
    fn a_whole_number_stays_below_its_limit() {
        assert_eq!(
            about_to_draw(u32::MAX).next_int_below(i32::MAX),
            i32::MAX - 1
        );
        assert_eq!(about_to_draw(u32::MAX).next_int_below(1), 0);
        assert_eq!(about_to_draw(0).next_int_below(7), 0);
        assert_eq!(about_to_draw(1 << 31).next_int_below(10), 5);
    }

    #[test]
    fn a_bool_is_bit_30() {
        assert!(about_to_draw(1 << 30).next_bool());
        assert!(!about_to_draw(!(1 << 30)).next_bool());
    }

    #[test]
    fn the_clock_seeds_two_generators_apart() {
        let (a, b) = (Lcg48::seeded_by_clock(), Lcg48::seeded_by_clock());
        assert_ne!(a.state, b.state);
    }
}

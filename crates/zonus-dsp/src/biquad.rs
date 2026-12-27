//! Biquads in transposed direct form II with the audio cookbook's coefficients (R. Bristow-Johnson,
//! "Cookbook formulae for audio EQ biquad filter coefficients"), first-order sections by the bilinear
//! transform, and Butterworth cascades of any order to 16. Written from the published formulas.
//!
//! Coefficients are worked out in `f64` and held in `f32`, normalised so a0 = 1; the filter runs in
//! `f32`. A frequency is clamped to 1 Hz .. 0.49 of the rate, where the formulas stay stable.

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coefficients {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Default for Coefficients {
    /// A wire.
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }
}

/// The Butterworth Q, for a second-order pass filter with no peak.
pub const BUTTERWORTH_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

impl Coefficients {
    /// `[b0, b1, b2]` and `[a0, a1, a2]`, normalised by a0.
    pub fn from_raw(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b0: (b[0] / a[0]) as f32,
            b1: (b[1] / a[0]) as f32,
            b2: (b[2] / a[0]) as f32,
            a1: (a[1] / a[0]) as f32,
            a2: (a[2] / a[0]) as f32,
        }
    }

    /// Coefficients designed in `f32`, normalised by the reciprocal of `a[0]` in `f32`: a filter
    /// whose original computed them in single precision, where the `f64` design
    /// differs in the last bits of a low corner.
    pub fn from_f32(b: [f32; 3], a: [f32; 3]) -> Self {
        let inv = 1.0 / a[0];
        Self {
            b0: b[0] * inv,
            b1: b[1] * inv,
            b2: b[2] * inv,
            a1: a[1] * inv,
            a2: a[2] * inv,
        }
    }

    /// `[b0, b1, b2, a1, a2]`, a0 being 1.
    pub fn as_array(&self) -> [f32; 5] {
        [self.b0, self.b1, self.b2, self.a1, self.a2]
    }

    fn w(sr: f64, hz: f64) -> (f64, f64) {
        let w0 = 2.0 * PI * hz.clamp(1.0, sr * 0.49) / sr;
        (w0.cos(), w0.sin())
    }

    /// The bilinear transform's prewarped `tan(pi f / fs)`, for the first-order sections.
    fn k(sr: f64, hz: f64) -> f64 {
        (PI * hz.clamp(1.0, sr * 0.49) / sr).tan()
    }

    pub fn low_pass(sr: f64, hz: f64, q: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let alpha = s / (2.0 * q);
        Self::from_raw(
            [(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        )
    }

    pub fn high_pass(sr: f64, hz: f64, q: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let alpha = s / (2.0 * q);
        Self::from_raw(
            [(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        )
    }

    /// A band pass whose peak is 0 dB (the cookbook's "constant 0 dB peak gain").
    pub fn band_pass(sr: f64, hz: f64, q: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let alpha = s / (2.0 * q);
        Self::from_raw([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn notch(sr: f64, hz: f64, q: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let alpha = s / (2.0 * q);
        Self::from_raw([1.0, -2.0 * c, 1.0], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    pub fn all_pass(sr: f64, hz: f64, q: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let alpha = s / (2.0 * q);
        Self::from_raw(
            [1.0 - alpha, -2.0 * c, 1.0 + alpha],
            [1.0 + alpha, -2.0 * c, 1.0 - alpha],
        )
    }

    pub fn peak(sr: f64, hz: f64, q: f64, gain_db: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let a = 10.0f64.powf(gain_db / 40.0);
        let alpha = s / (2.0 * q);
        Self::from_raw(
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        )
    }

    pub fn low_shelf(sr: f64, hz: f64, q: f64, gain_db: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let a = 10.0f64.powf(gain_db / 40.0);
        let beta = 2.0 * a.sqrt() * s / (2.0 * q);
        Self::from_raw(
            [
                a * ((a + 1.0) - (a - 1.0) * c + beta),
                2.0 * a * ((a - 1.0) - (a + 1.0) * c),
                a * ((a + 1.0) - (a - 1.0) * c - beta),
            ],
            [
                (a + 1.0) + (a - 1.0) * c + beta,
                -2.0 * ((a - 1.0) + (a + 1.0) * c),
                (a + 1.0) + (a - 1.0) * c - beta,
            ],
        )
    }

    pub fn high_shelf(sr: f64, hz: f64, q: f64, gain_db: f64) -> Self {
        let (c, s) = Self::w(sr, hz);
        let a = 10.0f64.powf(gain_db / 40.0);
        let beta = 2.0 * a.sqrt() * s / (2.0 * q);
        Self::from_raw(
            [
                a * ((a + 1.0) + (a - 1.0) * c + beta),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
                a * ((a + 1.0) + (a - 1.0) * c - beta),
            ],
            [
                (a + 1.0) - (a - 1.0) * c + beta,
                2.0 * ((a - 1.0) - (a + 1.0) * c),
                (a + 1.0) - (a - 1.0) * c - beta,
            ],
        )
    }

    /// A first-order low pass (b2 = a2 = 0).
    pub fn low_pass_1(sr: f64, hz: f64) -> Self {
        let k = Self::k(sr, hz);
        Self::from_raw([k, k, 0.0], [1.0 + k, k - 1.0, 0.0])
    }

    /// A first-order high pass.
    pub fn high_pass_1(sr: f64, hz: f64) -> Self {
        let k = Self::k(sr, hz);
        Self::from_raw([1.0, -1.0, 0.0], [1.0 + k, k - 1.0, 0.0])
    }

    /// A first-order all pass: flat, its phase -90 degrees at `hz`.
    pub fn all_pass_1(sr: f64, hz: f64) -> Self {
        let k = Self::k(sr, hz);
        Self::from_raw([k - 1.0, 1.0 + k, 0.0], [1.0 + k, k - 1.0, 0.0])
    }

    /// The response at `hz`, as (real, imaginary).
    fn response(&self, sr: f64, hz: f64) -> (f64, f64) {
        let w = 2.0 * PI * hz / sr;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let [b0, b1, b2, a1, a2] = self.as_array().map(f64::from);
        let (nr, ni) = (b0 + b1 * c1 + b2 * c2, -(b1 * s1 + b2 * s2));
        let (dr, di) = (1.0 + a1 * c1 + a2 * c2, -(a1 * s1 + a2 * s2));
        let d = dr * dr + di * di;
        ((nr * dr + ni * di) / d, (ni * dr - nr * di) / d)
    }

    /// The magnitude at `hz`, for a test or a picture.
    pub fn magnitude(&self, sr: f64, hz: f64) -> f64 {
        let (re, im) = self.response(sr, hz);
        (re * re + im * im).sqrt()
    }

    /// The phase at `hz`, radians.
    pub fn phase(&self, sr: f64, hz: f64) -> f64 {
        let (re, im) = self.response(sr, hz);
        im.atan2(re)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    pub c: Coefficients,
    s1: f32,
    s2: f32,
}

impl Biquad {
    pub fn new(c: Coefficients) -> Self {
        Self {
            c,
            s1: 0.0,
            s2: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let c = &self.c;
        let y = c.b0 * x + self.s1;
        self.s1 = c.b1 * x - c.a1 * y + self.s2;
        self.s2 = c.b2 * x - c.a2 * y;
        y
    }
}

/// The highest Butterworth order a [`Cascade`] holds.
pub const MAX_ORDER: usize = 16;

/// Biquads in series: a Butterworth low or high pass of any order up to [`MAX_ORDER`] (an odd
/// order ends in a first-order section), or sections set by hand. A fixed array: changing the order
/// allocates nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cascade {
    sections: [Biquad; MAX_ORDER / 2],
    len: usize,
}

impl Cascade {
    /// The Q of each second-order section of a Butterworth filter of `order`: `1 / (2 cos θ)`, θ a
    /// pole pair's angle from the negative real axis: `(2k + 1) π / (2 order)` for an even order,
    /// `(k + 1) π / order` for an odd one (whose real pole is the first-order section).
    pub fn butterworth_qs(order: usize) -> impl Iterator<Item = f64> {
        let n = order as f64;
        (0..order / 2).map(move |k| {
            let theta = if order.is_multiple_of(2) {
                (2 * k + 1) as f64 * PI / (2.0 * n)
            } else {
                (k + 1) as f64 * PI / n
            };
            1.0 / (2.0 * theta.cos())
        })
    }

    fn butterworth(
        order: usize,
        second: impl Fn(f64) -> Coefficients,
        first: impl Fn() -> Coefficients,
    ) -> Self {
        let order = order.clamp(1, MAX_ORDER);
        let mut c = Cascade::default();
        for q in Self::butterworth_qs(order) {
            c.push(second(q));
        }
        if !order.is_multiple_of(2) {
            c.push(first());
        }
        c
    }

    pub fn butterworth_low_pass(sr: f64, hz: f64, order: usize) -> Self {
        Self::butterworth(
            order,
            |q| Coefficients::low_pass(sr, hz, q),
            || Coefficients::low_pass_1(sr, hz),
        )
    }

    pub fn butterworth_high_pass(sr: f64, hz: f64, order: usize) -> Self {
        Self::butterworth(
            order,
            |q| Coefficients::high_pass(sr, hz, q),
            || Coefficients::high_pass_1(sr, hz),
        )
    }

    /// Adds a section at the end; past the capacity it is dropped.
    pub fn push(&mut self, c: Coefficients) {
        if self.len < self.sections.len() {
            self.sections[self.len] = Biquad::new(c);
            self.len += 1;
        }
    }

    /// New coefficients from `other` (same section count), the state kept: a cutoff swept while the
    /// filter runs.
    pub fn retune(&mut self, other: &Cascade) {
        self.len = other.len;
        for (s, o) in self.sections.iter_mut().zip(&other.sections) {
            s.c = o.c;
        }
    }

    pub fn sections(&self) -> usize {
        self.len
    }

    pub fn reset(&mut self) {
        for s in &mut self.sections {
            s.reset();
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        self.sections[..self.len]
            .iter_mut()
            .fold(x, |v, s| s.process(v))
    }

    pub fn magnitude(&self, sr: f64, hz: f64) -> f64 {
        self.sections[..self.len]
            .iter()
            .map(|s| s.c.magnitude(sr, hz))
            .product()
    }
}

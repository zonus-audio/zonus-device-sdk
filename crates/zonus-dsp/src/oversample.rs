//! Oversampling by two and four: a half-band low-pass FIR (a windowed sinc, its window Kaiser's)
//! that doubles the rate on the way up (zeros between the samples, the gain of two put back) and
//! halves it on the way down, cascaded for four times. Written from the textbook design: the ideal
//! half-band response `h[n] = sin(pi n / 2) / (pi n)` times a Kaiser window, linear in phase.

/// The half-band filter's length; its delay is `(TAPS - 1) / 2` samples at the higher rate.
pub const TAPS: usize = 63;
const BETA: f64 = 8.0;

use crate::window::bessel_i0;

fn coefficients() -> [f32; TAPS] {
    let m = (TAPS - 1) as f64 / 2.0;
    let norm = bessel_i0(BETA);
    let mut h = [0.0f32; TAPS];
    for (i, c) in h.iter_mut().enumerate() {
        let n = i as f64 - m;
        let ideal = if n == 0.0 {
            0.5
        } else {
            (std::f64::consts::FRAC_PI_2 * n).sin() / (std::f64::consts::PI * n)
        };
        let r = n / m;
        let window = bessel_i0(BETA * (1.0 - r * r).max(0.0).sqrt()) / norm;
        *c = (ideal * window) as f32;
    }
    h
}

/// Two samples in, one out, at half the rate.
#[derive(Clone, Debug)]
pub struct HalfBand {
    h: [f32; TAPS],
    history: [f32; TAPS],
    at: usize,
}

impl Default for HalfBand {
    fn default() -> Self {
        Self {
            h: coefficients(),
            history: [0.0; TAPS],
            at: 0,
        }
    }
}

impl HalfBand {
    pub fn reset(&mut self) {
        self.history = [0.0; TAPS];
        self.at = 0;
    }

    fn push(&mut self, x: f32) {
        self.history[self.at] = x;
        self.at = (self.at + 1) % TAPS;
    }

    fn output(&self) -> f32 {
        let mut acc = 0.0f32;
        for (k, c) in self.h.iter().enumerate() {
            acc += c * self.history[(self.at + TAPS - 1 - k) % TAPS];
        }
        acc
    }

    /// Two samples in, one out: down by two.
    pub fn process(&mut self, a: f32, b: f32) -> f32 {
        self.push(a);
        self.push(b);
        self.output()
    }

    /// One sample in, two out: up by two (the sample and a zero, filtered, times two).
    pub fn upsample(&mut self, x: f32) -> [f32; 2] {
        self.push(2.0 * x);
        let a = self.output();
        self.push(0.0);
        [a, self.output()]
    }

    /// The gain at `f`, a fraction of the input rate, for a test.
    pub fn response(f: f64) -> f64 {
        let h = coefficients();
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (k, c) in h.iter().enumerate() {
            let w = std::f64::consts::TAU * f * k as f64;
            re += f64::from(*c) * w.cos();
            im -= f64::from(*c) * w.sin();
        }
        (re * re + im * im).sqrt()
    }
}

/// A stereo decimator by 2 or 4: `factor` samples in, one out.
#[derive(Clone, Debug, Default)]
pub struct Decimator {
    first: [HalfBand; 2],
    second: [HalfBand; 2],
}

impl Decimator {
    pub fn reset(&mut self) {
        for h in self.first.iter_mut().chain(&mut self.second) {
            h.reset();
        }
    }

    /// One output frame from `input` (2 or 4 frames, oldest first).
    pub fn process(&mut self, input: &[[f32; 2]]) -> [f32; 2] {
        let mut out = [0.0f32; 2];
        for ch in 0..2 {
            out[ch] = match input.len() {
                4 => {
                    let a = self.second[ch].process(input[0][ch], input[1][ch]);
                    let b = self.second[ch].process(input[2][ch], input[3][ch]);
                    self.first[ch].process(a, b)
                }
                2 => self.first[ch].process(input[0][ch], input[1][ch]),
                _ => input.first().map_or(0.0, |f| f[ch]),
            };
        }
        out
    }
}

/// A stereo interpolator by 2 or 4: one frame in, `factor` out.
#[derive(Clone, Debug, Default)]
pub struct Interpolator {
    first: [HalfBand; 2],
    second: [HalfBand; 2],
}

impl Interpolator {
    pub fn reset(&mut self) {
        for h in self.first.iter_mut().chain(&mut self.second) {
            h.reset();
        }
    }

    /// `out.len()` frames (2 or 4; 1 copies the input) from one input frame.
    pub fn process(&mut self, x: [f32; 2], out: &mut [[f32; 2]]) {
        for ch in 0..2 {
            match out.len() {
                4 => {
                    let [a, b] = self.first[ch].upsample(x[ch]);
                    let [p, q] = self.second[ch].upsample(a);
                    let [r, s] = self.second[ch].upsample(b);
                    for (o, v) in out.iter_mut().zip([p, q, r, s]) {
                        o[ch] = v;
                    }
                }
                2 => {
                    let [a, b] = self.first[ch].upsample(x[ch]);
                    out[0][ch] = a;
                    out[1][ch] = b;
                }
                _ => {
                    if let Some(o) = out.first_mut() {
                        o[ch] = x[ch];
                    }
                }
            }
        }
    }
}

/// Input samples by which going up by `factor` (2 or 4) and down again delays the signal: each
/// half-band delays by `(TAPS - 1) / 2` at its higher rate.
pub fn round_trip_latency(factor: usize) -> f64 {
    let per = (TAPS - 1) as f64 / 2.0;
    match factor {
        4 => 2.0 * per / 2.0 + 2.0 * per / 4.0,
        2 => 2.0 * per / 2.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_half_band_passes_the_band_and_stops_the_alias() {
        let db = |f: f64| 20.0 * HalfBand::response(f).log10();
        // At twice 48 kHz: 20 kHz passes, 28 kHz and up (which would fold to 20 kHz and down) does not.
        let (pass, stop) = (db(20_000.0 / 96_000.0), db(28_000.0 / 96_000.0));
        println!("20 kHz {pass:.3} dB, 28 kHz {stop:.1} dB");
        assert!(pass.abs() < 0.1);
        assert!(stop < -75.0);
    }
}

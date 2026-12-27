//! Window functions for spectra and FIR design (F. J. Harris, "On the use of windows for harmonic
//! analysis with the discrete Fourier transform", 1978): the cosine-sum family and Kaiser's.
//!
//! A *symmetric* window (for FIR design) has equal ends; a *periodic* one (for a spectrum) is the
//! symmetric window one longer with its last point dropped, so it tiles under overlap-add.

use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Window {
    Rectangular,
    Hann,
    Hamming,
    /// The exact-ish three-term Blackman (0.42, 0.5, 0.08).
    Blackman,
    /// The four-term Blackman-Harris, -92 dB side lobes.
    BlackmanHarris,
    /// The five-term flat top: amplitudes read right off a bin's peak.
    FlatTop,
    /// Kaiser's, with its shape parameter beta.
    Kaiser(f64),
}

/// The zeroth-order modified Bessel function of the first kind, by its series.
pub fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1.0e-12 * sum {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

impl Window {
    fn cosine_sum(a: &[f64], x: f64) -> f64 {
        a.iter()
            .enumerate()
            .map(|(k, c)| {
                let s = if k % 2 == 0 { 1.0 } else { -1.0 };
                s * c * (TAU * k as f64 * x).cos()
            })
            .sum()
    }

    /// The window at `x` in 0..=1 (0 and 1 its ends).
    pub fn at(self, x: f64) -> f64 {
        match self {
            Window::Rectangular => 1.0,
            Window::Hann => Self::cosine_sum(&[0.5, 0.5], x),
            Window::Hamming => Self::cosine_sum(&[0.54, 0.46], x),
            Window::Blackman => Self::cosine_sum(&[0.42, 0.5, 0.08], x),
            Window::BlackmanHarris => Self::cosine_sum(&[0.35875, 0.48829, 0.14128, 0.01168], x),
            Window::FlatTop => Self::cosine_sum(
                &[
                    0.21557895,
                    0.41663158,
                    0.277263158,
                    0.083578947,
                    0.006947368,
                ],
                x,
            ),
            Window::Kaiser(beta) => {
                let r = 2.0 * x - 1.0;
                bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(beta)
            }
        }
    }

    /// Fills `out` with the window, symmetric or periodic.
    pub fn fill(self, out: &mut [f32], periodic: bool) {
        let n = out.len();
        let span = if periodic { n } else { n.saturating_sub(1) }.max(1) as f64;
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.at(i as f64 / span) as f32;
        }
    }

    /// The mean of the window over `n` points: what a sine's peak in the spectrum is scaled by.
    pub fn coherent_gain(self, n: usize, periodic: bool) -> f64 {
        let mut w = vec![0.0f32; n];
        self.fill(&mut w, periodic);
        w.iter().map(|v| f64::from(*v)).sum::<f64>() / n as f64
    }
}

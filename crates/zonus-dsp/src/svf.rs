//! The state-variable filter by the topology-preserving transform (V. Zavalishin, "The Art of VA
//! Filter Design", ch. 4; A. Simper's trapezoidal form): two trapezoidal integrators, its cutoff and
//! resonance free to move every sample without the zipper or the blow-up of the Chamberlin SVF.
//! Every output from one pass: low, band and high pass, and what they add up to.

use std::f64::consts::PI;

/// The outputs of one sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SvfOut {
    pub low: f32,
    /// The band pass whose gain at the cutoff is Q (the integrator's own).
    pub band: f32,
    pub high: f32,
}

impl SvfOut {
    /// The band pass scaled to 0 dB at the cutoff.
    pub fn band_normalised(&self, k: f32) -> f32 {
        k * self.band
    }

    pub fn notch(&self) -> f32 {
        self.low + self.high
    }

    /// Flat; the phase turns a full circle across the cutoff.
    pub fn all_pass(&self, k: f32) -> f32 {
        self.low + self.high - k * self.band
    }

    /// A resonant peak at the cutoff (low minus high).
    pub fn peak(&self) -> f32 {
        self.low - self.high
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Svf {
    /// `1 / Q`, the damping.
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// Cutoff `hz` (clamped below 0.49 of the rate) and resonance `q`; the state is kept.
    pub fn set(&mut self, sr: f64, hz: f64, q: f64) {
        let g = (PI * hz.clamp(1.0, sr * 0.49) / sr).tan();
        let k = 1.0 / q.max(1e-3);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        self.k = k as f32;
        self.a1 = a1 as f32;
        self.a2 = a2 as f32;
        self.a3 = (g * a2) as f32;
    }

    /// The damping `1 / Q` the outputs' combinations take.
    pub fn k(&self) -> f32 {
        self.k
    }

    pub fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }

    pub fn process(&mut self, x: f32) -> SvfOut {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        SvfOut {
            low: v2,
            band: v1,
            high: x - self.k * v1 - v2,
        }
    }
}

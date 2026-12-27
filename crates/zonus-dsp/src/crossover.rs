//! A Linkwitz-Riley crossover of the fourth order: two Butterworth state-variable sections (the
//! topology-preserving transform, as in [`crate::svf`]) cascaded on each side, so the two outputs
//! are -6 dB at the crossover, in phase, and sum to an all-pass.

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, Default)]
pub struct LinkwitzRiley4 {
    g: f32,
    h: f32,
    s: [f32; 8],
}

impl LinkwitzRiley4 {
    pub fn set(&mut self, sr: f64, hz: f64) {
        let g = (PI * hz / sr).tan() as f32;
        self.g = g;
        self.h = 1.0 / (1.0 + std::f32::consts::SQRT_2 * g + g * g);
    }

    pub fn reset(&mut self) {
        self.s = [0.0; 8];
    }

    /// One section: (low, high) of `x` from the states at `k`.
    fn svf(&mut self, k: usize, x: f32) -> (f32, f32) {
        let (g, h, r2) = (self.g, self.h, std::f32::consts::SQRT_2);
        let hp = (x - (r2 + g) * self.s[k] - self.s[k + 1]) * h;
        let bp = g * hp + self.s[k];
        self.s[k] = g * hp + bp;
        let lp = g * bp + self.s[k + 1];
        self.s[k + 1] = g * bp + lp;
        (lp, hp)
    }

    /// (low, high).
    pub fn process(&mut self, x: f32) -> (f32, f32) {
        let (l1, _) = self.svf(0, x);
        let (l2, _) = self.svf(2, l1);
        let (_, h1) = self.svf(4, x);
        let (_, h2) = self.svf(6, h1);
        (l2, h2)
    }

    /// Low plus high: what a band that is not split here passes through so its phase matches the
    /// bands that are (a multiband's compensation).
    pub fn all_pass(&mut self, x: f32) -> f32 {
        let (l, h) = self.process(x);
        l + h
    }
}

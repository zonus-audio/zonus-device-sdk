//! An envelope follower: a one-pole smoother with its own attack and release, on the signal's
//! magnitude (peak) or its square (RMS, the root taken on the way out). What a compressor, a gate
//! and a meter detect with.
//!
//! What an attack "time" means is a definition, not a fact, and devices differ: [`Time`] names it.

/// What a time of `t` means: how far a step has risen (or fallen) after `t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Time {
    /// The time constant: 1 - 1/e (63.2 %) of the step.
    Constant,
    /// The given fraction of the step (0.99 is "99 % after t").
    Settle(f64),
}

impl Time {
    /// The smoother's coefficient for `ms` at `sr`: `c` with `1 - c^n = fraction` after `n` samples.
    pub fn coefficient(self, sr: f64, ms: f64) -> f32 {
        let n = ms * 0.001 * sr;
        if n <= 0.0 {
            return 0.0;
        }
        let remain = match self {
            Time::Constant => (-1.0f64).exp(),
            Time::Settle(f) => 1.0 - f.clamp(1e-9, 1.0 - 1e-12),
        };
        (remain.ln() / n).exp() as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Detector {
    #[default]
    Peak,
    Rms,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Ballistics {
    attack: f32,
    release: f32,
    detector: Detector,
    state: f32,
}

impl Ballistics {
    pub fn set(
        &mut self,
        sr: f64,
        attack_ms: f64,
        release_ms: f64,
        time: Time,
        detector: Detector,
    ) {
        self.attack = time.coefficient(sr, attack_ms);
        self.release = time.coefficient(sr, release_ms);
        self.detector = detector;
    }

    pub fn reset(&mut self) {
        self.state = 0.0;
    }

    /// The envelope after `x`: a level (peak) or an RMS level, never negative.
    pub fn process(&mut self, x: f32) -> f32 {
        let v = match self.detector {
            Detector::Peak => x.abs(),
            Detector::Rms => x * x,
        };
        let c = if v > self.state {
            self.attack
        } else {
            self.release
        };
        self.state = v + c * (self.state - v);
        match self.detector {
            Detector::Peak => self.state,
            Detector::Rms => self.state.sqrt(),
        }
    }
}

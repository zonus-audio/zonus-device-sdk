//! One metronome click: a sine burst under a squared decay (the C++ `sdk/dsp/ClickVoice.h`, its
//! arithmetic to the bit). The app's metronome and the Metronome device both play it, so the two
//! cannot drift apart in pitch, length or shape.
//!
//! **Monophonic on purpose**: a click that overlaps itself is a drone at a fast tempo, so starting
//! one replaces the one sounding. No allocation, no lock: plain arithmetic for the audio thread.

#[derive(Clone, Debug)]
pub struct ClickVoice {
    sample_rate: f64,
    phase: f64,
    phase_inc: f64,
    gain: f32,
    length: i32,
    remaining: i32,
}

impl Default for ClickVoice {
    fn default() -> Self {
        Self {
            sample_rate: 44100.0,
            phase: 0.0,
            phase_inc: 0.0,
            gain: 0.0,
            length: 0,
            remaining: 0,
        }
    }
}

impl ClickVoice {
    /// The rate it plays at (44.1 kHz for none given); whatever was sounding stops.
    pub fn prepare(&mut self, sample_rate: f64) {
        self.sample_rate = if sample_rate > 0.0 {
            sample_rate
        } else {
            44100.0
        };
        self.remaining = 0;
    }

    /// Begins a click of `hz` at peak `amp`, `length_ms` long; under a sample still yields one
    /// sample rather than silence.
    pub fn start(&mut self, hz: f64, amp: f32, length_ms: f64) {
        self.length = ((0.001 * length_ms * self.sample_rate) as i32).max(1);
        self.remaining = self.length;
        self.phase = 0.0;
        self.phase_inc = 2.0 * std::f64::consts::PI * hz / self.sample_rate;
        self.gain = amp;
    }

    pub fn is_active(&self) -> bool {
        self.remaining > 0
    }

    /// Silences it now: for a caller about to play the click some other way (the app's sample
    /// voice), which must not leave a tone decaying under it.
    pub fn stop(&mut self) {
        self.remaining = 0;
    }

    /// The next sample, 0 once the click has finished; it advances either way, so a caller can run
    /// it across a whole block.
    pub fn next_sample(&mut self) -> f32 {
        if self.remaining <= 0 {
            return 0.0;
        }
        // Squared, so the decay is fast at the start and the tail short: a linear fade on a 40 ms
        // burst reads as a beep, and a click has to be a transient to be played to.
        let env = self.remaining as f32 / self.length as f32;
        let s = self.gain * env * env * self.phase.sin() as f32;
        self.phase += self.phase_inc;
        self.remaining -= 1;
        s
    }
}

//! A device's output, and its input, as its editor sees them: the newest frames, the mean of the main
//! bus's channels, copied by the audio thread into a ring of atomics while an editor watches, and
//! read by the editor to draw (a scope, a meter, an input-against-output spectrum).
//!
//! The audio thread takes no lock and allocates nothing here: one relaxed store a frame while
//! somebody watches, one load a piece while nobody does. A read may see a piece half written; for a
//! picture that is drawn again a frame later that is harmless, and nothing here is unsafe.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// How many frames the ring keeps: a little under 0.1 s at 48 kHz.
pub const OUTPUT_FRAMES: usize = 4096;

pub(crate) struct Monitor {
    ring: Box<[AtomicU32]>,
    /// Frames written since the instance was made; the ring's next slot is this modulo its size.
    written: AtomicU64,
    watchers: AtomicU32,
    /// The rate the host activated the device at, as `f64` bits; 0 before.
    rate: AtomicU64,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            ring: (0..OUTPUT_FRAMES).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicU64::new(0),
            watchers: AtomicU32::new(0),
            rate: AtomicU64::new(0),
        }
    }

    pub fn set_rate(&self, rate: f64) {
        self.rate.store(rate.to_bits(), Ordering::Relaxed);
    }

    pub fn rate(&self) -> Option<f64> {
        let r = f64::from_bits(self.rate.load(Ordering::Relaxed));
        (r > 0.0).then_some(r)
    }

    /// Audio thread: the first `len` frames of `channels`, averaged, when somebody watches.
    pub fn push(&self, channels: &[Vec<f32>], len: usize) {
        if self.watchers.load(Ordering::Relaxed) == 0 || channels.is_empty() {
            return;
        }
        let scale = 1.0 / channels.len() as f32;
        let mut at = self.written.load(Ordering::Relaxed);
        for i in 0..len {
            let sum: f32 = channels
                .iter()
                .map(|c| c.get(i).copied().unwrap_or(0.0))
                .sum();
            self.ring[(at % OUTPUT_FRAMES as u64) as usize]
                .store((sum * scale).to_bits(), Ordering::Relaxed);
            at += 1;
        }
        self.written.store(at, Ordering::Release);
    }

    /// The newest `out.len()` frames (at most [`OUTPUT_FRAMES`]), oldest first, zero where none was
    /// written yet; the frames written so far, so a reader can tell whether anything new came.
    pub fn read(&self, out: &mut [f32]) -> u64 {
        let end = self.written.load(Ordering::Acquire);
        let n = out.len().min(OUTPUT_FRAMES);
        let skip = out.len() - n;
        out[..skip].fill(0.0);
        for (k, slot) in out[skip..].iter_mut().enumerate() {
            let frame = end as i64 - n as i64 + k as i64;
            *slot = if frame < 0 {
                0.0
            } else {
                f32::from_bits(
                    self.ring[(frame as u64 % OUTPUT_FRAMES as u64) as usize]
                        .load(Ordering::Relaxed),
                )
            };
        }
        end
    }
}

/// While held, the audio thread copies its output for the editor ([`crate::EditorContext::watch_output`]).
pub struct OutputWatch {
    pub(crate) shared: Arc<crate::editor::Shared>,
}

impl OutputWatch {
    pub(crate) fn new(shared: Arc<crate::editor::Shared>) -> Self {
        shared.output.watchers.fetch_add(1, Ordering::AcqRel);
        Self { shared }
    }
}

impl Drop for OutputWatch {
    fn drop(&mut self) {
        self.shared.output.watchers.fetch_sub(1, Ordering::AcqRel);
    }
}

/// While held, the audio thread copies the main bus's input, before the device processes it, for
/// the editor ([`crate::EditorContext::watch_input`]).
pub struct InputWatch {
    pub(crate) shared: Arc<crate::editor::Shared>,
}

impl InputWatch {
    pub(crate) fn new(shared: Arc<crate::editor::Shared>) -> Self {
        shared.input.watchers.fetch_add(1, Ordering::AcqRel);
        Self { shared }
    }
}

impl Drop for InputWatch {
    fn drop(&mut self) {
        self.shared.input.watchers.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_copied_unless_somebody_watches_and_the_newest_frames_come_back_in_order() {
        let m = Monitor::new();
        m.push(&[vec![1.0; 8], vec![1.0; 8]], 8);
        let mut out = [9.0f32; 4];
        assert_eq!(m.read(&mut out), 0, "nobody watched: nothing written");
        assert_eq!(out, [0.0; 4]);

        m.watchers.fetch_add(1, Ordering::AcqRel);
        let left: Vec<f32> = (0..6).map(|i| i as f32).collect();
        let right: Vec<f32> = (0..6).map(|i| i as f32 + 2.0).collect();
        m.push(&[left, right], 6);
        assert_eq!(m.read(&mut out), 6);
        // The mean of the two channels, (i + i + 2) / 2, of frames 2..6.
        assert_eq!(out, [3.0, 4.0, 5.0, 6.0]);

        let mut wide = [9.0f32; 8];
        m.read(&mut wide);
        assert_eq!(
            wide,
            [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            "zero before the first frame"
        );
    }

    #[test]
    fn the_ring_wraps_and_keeps_the_newest() {
        let m = Monitor::new();
        m.watchers.fetch_add(1, Ordering::AcqRel);
        let total = OUTPUT_FRAMES + 100;
        let ramp: Vec<f32> = (0..total).map(|i| i as f32).collect();
        m.push(&[ramp], total);
        let mut out = [0.0f32; 3];
        assert_eq!(m.read(&mut out), total as u64);
        let last = total as f32;
        assert_eq!(out, [last - 3.0, last - 2.0, last - 1.0]);
    }
}

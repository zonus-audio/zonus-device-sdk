//! What the audio thread publishes for the host and the editor besides its output: the gain
//! reduction (`gain-reduction/1`) and the device's metering slots. One relaxed atomic store a value;
//! a reader may see one value a block old, which a meter redrawn a frame later never shows.

use std::sync::atomic::{AtomicU32, Ordering};

pub(crate) struct Reports {
    gain_reduction: AtomicU32,
    meters: Box<[AtomicU32]>,
}

impl Reports {
    pub fn new(meter_slots: usize) -> Self {
        Self {
            gain_reduction: AtomicU32::new(0.0f32.to_bits()),
            meters: (0..meter_slots).map(|_| AtomicU32::new(0)).collect(),
        }
    }

    /// At most 0 dB: a reduction, never a gain (the spec's `get_db`).
    pub fn set_gain_reduction_db(&self, db: f32) {
        let db = if db.is_nan() { 0.0 } else { db.min(0.0) };
        self.gain_reduction.store(db.to_bits(), Ordering::Relaxed);
    }

    pub fn gain_reduction_db(&self) -> f32 {
        f32::from_bits(self.gain_reduction.load(Ordering::Relaxed))
    }

    pub fn set_meter(&self, slot: usize, value: f32) {
        if let Some(m) = self.meters.get(slot) {
            m.store(value.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn meter(&self, slot: usize) -> f32 {
        self.meters
            .get(slot)
            .map_or(0.0, |m| f32::from_bits(m.load(Ordering::Relaxed)))
    }
}

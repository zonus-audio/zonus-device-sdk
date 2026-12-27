//! A ring buffer read at any fractional delay, as many times per sample as you like.
//!
//! There is only a write head: a read is "this many samples ago", worked out from it, so reading has
//! no side effects. Convention: write first, then read; after `write`, a delay of 0 is the sample
//! just written. The Zonus C++ devices' `FractionalDelayLine`, arithmetic for arithmetic, so a port
//! of a device that reads one stays bit-identical; [`FractionalDelayLine::read_cubic`] adds a
//! four-point Lagrange read for the devices that want less of linear interpolation's dulling.

pub const MAX_CHANNELS: usize = 2;

#[derive(Clone, Debug, Default)]
pub struct FractionalDelayLine {
    buffers: [Vec<f32>; MAX_CHANNELS],
    write_index: [usize; MAX_CHANNELS],
    channels: usize,
}

impl FractionalDelayLine {
    pub fn prepare(&mut self, channels: usize, max_delay_samples: usize) {
        self.channels = channels.clamp(1, MAX_CHANNELS);
        // A couple of samples of headroom so a read at exactly the maximum still has a second point
        // to interpolate towards.
        let size = (max_delay_samples + 4).max(4);
        for b in &mut self.buffers {
            *b = vec![0.0; size];
        }
        self.reset();
    }

    pub fn reset(&mut self) {
        for b in &mut self.buffers {
            b.fill(0.0);
        }
        self.write_index = [0; MAX_CHANNELS];
    }

    pub fn write(&mut self, channel: usize, sample: f32) {
        if channel >= self.channels {
            return;
        }
        let buf = &mut self.buffers[channel];
        buf[self.write_index[channel]] = sample;
        self.write_index[channel] = (self.write_index[channel] + 1) % buf.len();
    }

    /// `delay_samples` samples ago, linearly interpolated. Reading further back than the line holds
    /// wraps onto stale audio rather than out of bounds.
    pub fn read(&self, channel: usize, delay_samples: f32) -> f32 {
        if channel >= self.channels {
            return 0.0;
        }
        let buf = &self.buffers[channel];
        let size = buf.len();
        // The write head has already moved past the newest sample, so a delay of 0 is one back.
        let mut pos = self.write_index[channel] as f32 - 1.0 - delay_samples.max(0.0);
        while pos < 0.0 {
            pos += size as f32;
        }
        let i0 = (pos as i64).clamp(0, size as i64 - 1) as usize;
        let i1 = (i0 + 1) % size;
        let frac = pos - i0 as f32;
        // Fused as clang fuses the C++ line's expression.
        crate::contract::mul_add(buf[i0], 1.0 - frac, buf[i1] * frac)
    }

    /// `delay_samples` samples ago by four-point (third-order) Lagrange interpolation, through the
    /// samples one before and two after the linear read's pair. Exact for a cubic.
    pub fn read_cubic(&self, channel: usize, delay_samples: f32) -> f32 {
        if channel >= self.channels {
            return 0.0;
        }
        let buf = &self.buffers[channel];
        let size = buf.len();
        let mut pos = self.write_index[channel] as f32 - 1.0 - delay_samples.max(0.0);
        while pos < 0.0 {
            pos += size as f32;
        }
        let i1 = (pos as i64).clamp(0, size as i64 - 1) as usize;
        let d = pos - i1 as f32;
        let at = |o: isize| buf[((i1 + size) as isize + o) as usize % size];
        let (ym1, y0, y1, y2) = (at(-1), at(0), at(1), at(2));
        // Lagrange's basis at the nodes -1, 0, 1, 2.
        let c_m1 = -d * (d - 1.0) * (d - 2.0) / 6.0;
        let c_0 = (d + 1.0) * (d - 1.0) * (d - 2.0) / 2.0;
        let c_1 = -(d + 1.0) * d * (d - 2.0) / 2.0;
        let c_2 = (d + 1.0) * d * (d - 1.0) / 6.0;
        ym1 * c_m1 + y0 * c_0 + y1 * c_1 + y2 * c_2
    }
}

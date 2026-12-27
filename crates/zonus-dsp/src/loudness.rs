//! ITU-R BS.1770 / EBU R128 loudness, a port of the C++ app's `sdk/dsp/LoudnessMeter`, with its
//! K-weighting designed as BS.1770 gives it (see [`k_weighting`]); `tests/conformance.rs` checks it
//! against BS.1770's coefficients and EBU Tech 3341/3342, `tests/loudness.rs` against the C++ class.
//!
//! K-weighting (a high-shelf "head" filter and a ~38 Hz high-pass) per channel, summed over 100 ms
//! segments, then:
//! - **momentary** loudness over 400 ms, **short-term** over 3 s;
//! - **integrated** (gated) loudness: absolute gate at -70 LUFS, relative gate 10 LU below the
//!   ungated mean, kept in a fixed histogram of 0.1 LU bins;
//! - **loudness range** (LRA): short-term blocks gated at -70 LUFS and 20 LU below their mean, the
//!   spread from the 10th to the 95th percentile.
//!
//! [`LoudnessMeter::process`] runs on the audio thread and allocates nothing (the ring and the
//! histograms are fixed arrays). The readings are atomics in a [`LoudnessReadings`] the meter shares
//! (`readings()`), for a GUI thread to read while the audio thread writes; a reset asked there is
//! applied at the next block. Values are LUFS (LU for the range); silence reads
//! [`SILENCE_FLOOR`](LoudnessMeter::SILENCE_FLOOR).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// BS.1770's loudness offset.
const OFFSET: f64 = -0.691;
const MAX_CH: usize = 2;
/// 30 segments of 100 ms: the 3 s short-term window.
const RING: usize = 30;
/// -70.0 .. +5.0 LUFS at 0.1 LU.
const BINS: usize = 751;
const HIST_BOTTOM: f64 = -70.0;
const HIST_STEP: f64 = 0.1;

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new(c: [f64; 5]) -> Biquad {
        Biquad {
            b0: c[0],
            b1: c[1],
            b2: c[2],
            a1: c[3],
            a2: c[4],
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Transposed direct form II in double, the output narrowed to float, as the C++ class.
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let x = f64::from(x);
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y as f32
    }
}

/// The two K-weighting stages at a rate, each `[b0, b1, b2, a1, a2]` (a0 = 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KWeighting {
    /// Stage 1, the high-shelf "head" filter.
    pub shelf: [f64; 5],
    /// Stage 2, the ~38 Hz high-pass.
    pub high_pass: [f64; 5],
}

/// The K-weighting at `fs`, designed as libebur128 designs it (bilinear, `K = tan(pi f0 / fs)`):
/// at 48 kHz it is BS.1770's own table, to its 14 digits. The C++ meter before 2026-10-22 used the
/// RBJ cookbook's shelf and high-pass with the same f0/Q/gain, which come out 0.26 dB short at
/// 1 kHz, so every reading was 0.26 LU low.
#[allow(clippy::excessive_precision)] // the constants as BS.1770 and libebur128 give them
pub fn k_weighting(fs: f64) -> KWeighting {
    // Stage 1: the shelf.
    let (f0, gain_db, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = [
        (vh + vb * k / q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / q + k * k) / a0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    ];
    // Stage 2: the high-pass, its numerator BS.1770's [1, -2, 1].
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = [
        1.0,
        -2.0,
        1.0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    ];
    KWeighting { shelf, high_pass }
}

#[derive(Clone, Copy, Default)]
struct Seg {
    sum_sq: [f64; MAX_CH],
    n: i32,
}

/// The meter's readings, shared between the audio thread (which writes them) and any other
/// (which reads them, and may ask for a reset).
pub struct LoudnessReadings {
    momentary: AtomicU32,
    short_term: AtomicU32,
    integrated: AtomicU32,
    max_momentary: AtomicU32,
    max_short_term: AtomicU32,
    lra: AtomicU32,
    needs_reset: AtomicBool,
}

fn load(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

fn store(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Relaxed);
}

impl LoudnessReadings {
    fn new() -> Self {
        let floor = || AtomicU32::new(LoudnessMeter::SILENCE_FLOOR.to_bits());
        Self {
            momentary: floor(),
            short_term: floor(),
            integrated: floor(),
            max_momentary: floor(),
            max_short_term: floor(),
            lra: AtomicU32::new(0f32.to_bits()),
            needs_reset: AtomicBool::new(false),
        }
    }

    pub fn momentary_lufs(&self) -> f32 {
        load(&self.momentary)
    }

    pub fn short_term_lufs(&self) -> f32 {
        load(&self.short_term)
    }

    pub fn integrated_lufs(&self) -> f32 {
        load(&self.integrated)
    }

    pub fn max_momentary(&self) -> f32 {
        load(&self.max_momentary)
    }

    pub fn max_short_term(&self) -> f32 {
        load(&self.max_short_term)
    }

    /// LU.
    pub fn loudness_range(&self) -> f32 {
        load(&self.lra)
    }

    /// Restarts the gated measurement (integrated, range and the max holds) at the next block.
    pub fn reset_integrated(&self) {
        self.needs_reset.store(true, Ordering::Relaxed);
    }
}

pub struct LoudnessMeter {
    sr: f64,
    shelf: [Biquad; MAX_CH],
    hp: [Biquad; MAX_CH],
    /// The 100 ms segment being summed.
    seg_sum_sq: [f64; MAX_CH],
    seg_samples: i32,
    seg_target: i32,
    /// The last `RING` finished segments.
    ring: [Seg; RING],
    ring_pos: usize,
    ring_count: usize,
    /// Gating histograms: 400 ms blocks (integrated) and 3 s blocks (range).
    hist: [i32; BINS],
    hist_lra: [i32; BINS],
    readings: Arc<LoudnessReadings>,
}

impl Default for LoudnessMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl LoudnessMeter {
    pub const SILENCE_FLOOR: f32 = -100.0;

    /// A meter prepared for 48 kHz.
    pub fn new() -> Self {
        let mut m = Self {
            sr: 48000.0,
            shelf: [Biquad::default(); MAX_CH],
            hp: [Biquad::default(); MAX_CH],
            seg_sum_sq: [0.0; MAX_CH],
            seg_samples: 0,
            seg_target: 4800,
            ring: [Seg::default(); RING],
            ring_pos: 0,
            ring_count: 0,
            hist: [0; BINS],
            hist_lra: [0; BINS],
            readings: Arc::new(LoudnessReadings::new()),
        };
        m.prepare(48000.0);
        m
    }

    /// The readings, for another thread to hold.
    pub fn readings(&self) -> &Arc<LoudnessReadings> {
        &self.readings
    }

    /// Sets the rate and clears everything (filters, windows, histograms, readings).
    pub fn prepare(&mut self, sample_rate: f64) {
        self.sr = if sample_rate > 0.0 {
            sample_rate
        } else {
            48000.0
        };
        self.seg_target = ((self.sr * 0.1).round() as i32).max(1);
        // BS.1770 K-weighting, the same on both channels.
        let k = k_weighting(self.sr);
        self.shelf = [Biquad::new(k.shelf); MAX_CH];
        self.hp = [Biquad::new(k.high_pass); MAX_CH];
        self.clear_gating();
        let r = &self.readings;
        store(&r.momentary, Self::SILENCE_FLOOR);
        store(&r.short_term, Self::SILENCE_FLOOR);
        r.needs_reset.store(false, Ordering::Relaxed);
    }

    /// Windows, histograms and the gated readings back to nothing.
    fn clear_gating(&mut self) {
        self.ring = [Seg::default(); RING];
        self.ring_pos = 0;
        self.ring_count = 0;
        self.hist = [0; BINS];
        self.hist_lra = [0; BINS];
        self.seg_sum_sq = [0.0; MAX_CH];
        self.seg_samples = 0;
        let r = &self.readings;
        store(&r.integrated, Self::SILENCE_FLOOR);
        store(&r.max_momentary, Self::SILENCE_FLOOR);
        store(&r.max_short_term, Self::SILENCE_FLOOR);
        store(&r.lra, 0.0);
    }

    /// One block: up to two channels of `frames` samples each. Real-time safe.
    pub fn process(&mut self, channels: &[&[f32]], frames: usize) {
        if self.readings.needs_reset.swap(false, Ordering::Relaxed) {
            self.clear_gating();
        }
        for i in 0..frames {
            for (ch, data) in channels.iter().take(MAX_CH).enumerate() {
                let Some(&x) = data.get(i) else {
                    continue;
                };
                let y = self.hp[ch].process(self.shelf[ch].process(x));
                self.seg_sum_sq[ch] += f64::from(y) * f64::from(y);
            }
            self.seg_samples += 1;
            if self.seg_samples >= self.seg_target {
                self.push_segment();
            }
        }
    }

    pub fn momentary_lufs(&self) -> f32 {
        self.readings.momentary_lufs()
    }

    pub fn short_term_lufs(&self) -> f32 {
        self.readings.short_term_lufs()
    }

    pub fn integrated_lufs(&self) -> f32 {
        self.readings.integrated_lufs()
    }

    pub fn max_momentary(&self) -> f32 {
        self.readings.max_momentary()
    }

    pub fn max_short_term(&self) -> f32 {
        self.readings.max_short_term()
    }

    pub fn loudness_range(&self) -> f32 {
        self.readings.loudness_range()
    }

    pub fn reset_integrated(&self) {
        self.readings.reset_integrated();
    }

    fn block_loudness(sum_l: f64, sum_r: f64, samples: i32) -> f64 {
        if samples <= 0 {
            return f64::from(Self::SILENCE_FLOOR);
        }
        // Channel weights G = 1 for left and right.
        let z = sum_l / f64::from(samples) + sum_r / f64::from(samples);
        if z <= 1.0e-12 {
            return f64::from(Self::SILENCE_FLOOR);
        }
        OFFSET + 10.0 * z.log10()
    }

    fn window_loudness(&self, segs: usize) -> f64 {
        let used = segs.min(self.ring_count);
        let (mut l, mut r, mut n) = (0.0, 0.0, 0);
        for k in 1..=used {
            let s = &self.ring[(self.ring_pos + RING - k) % RING];
            l += s.sum_sq[0];
            r += s.sum_sq[1];
            n += s.n;
        }
        Self::block_loudness(l, r, n)
    }

    fn bin_of(lufs: f64) -> usize {
        (((lufs - HIST_BOTTOM) / HIST_STEP).round() as i32).clamp(0, BINS as i32 - 1) as usize
    }

    fn push_segment(&mut self) {
        self.ring[self.ring_pos] = Seg {
            sum_sq: self.seg_sum_sq,
            n: self.seg_samples,
        };
        self.ring_pos = (self.ring_pos + 1) % RING;
        self.ring_count = (self.ring_count + 1).min(RING);
        self.seg_sum_sq = [0.0; MAX_CH];
        self.seg_samples = 0;

        let mom = self.window_loudness(4) as f32; // 400 ms
        let st = self.window_loudness(30) as f32; // 3 s
        {
            let r = &self.readings;
            store(&r.momentary, mom);
            store(&r.short_term, st);
            if mom > r.max_momentary() {
                store(&r.max_momentary, mom);
            }
            if st > r.max_short_term() {
                store(&r.max_short_term, st);
            }
        }
        // The integrated measure's block: the 400 ms window at a 100 ms hop.
        if self.ring_count >= 4 && mom >= -70.0 {
            self.hist[Self::bin_of(f64::from(mom))] += 1;
            self.update_integrated();
        }
        // The range's block: the 3 s window.
        if self.ring_count >= 30 && st >= -70.0 {
            self.hist_lra[Self::bin_of(f64::from(st))] += 1;
            self.update_lra();
        }
    }

    fn energy_at(bin: usize) -> f64 {
        10f64.powf(((HIST_BOTTOM + bin as f64 * HIST_STEP) + 0.691) / 10.0)
    }

    /// Count and energy sum of the histogram from `from` up.
    fn sums(hist: &[i32; BINS], from: usize) -> (i64, f64) {
        let (mut total, mut sum) = (0i64, 0.0);
        for (b, &c) in hist.iter().enumerate().skip(from) {
            if c > 0 {
                total += i64::from(c);
                sum += f64::from(c) * Self::energy_at(b);
            }
        }
        (total, sum)
    }

    fn update_integrated(&mut self) {
        let (total, sum) = Self::sums(&self.hist, 0);
        if total == 0 {
            return;
        }
        let rel_gate = (OFFSET + 10.0 * (sum / total as f64).log10()) - 10.0;
        let (total2, sum2) = Self::sums(&self.hist, Self::bin_of(rel_gate));
        if total2 > 0 {
            store(
                &self.readings.integrated,
                (OFFSET + 10.0 * (sum2 / total2 as f64).log10()) as f32,
            );
        }
    }

    fn update_lra(&mut self) {
        let (total, sum) = Self::sums(&self.hist_lra, 0);
        if total == 0 {
            return;
        }
        // EBU LRA: the relative gate 20 LU below the ungated mean.
        let rel_gate = (OFFSET + 10.0 * (sum / total as f64).log10()) - 20.0;
        let rel_bin = Self::bin_of(rel_gate);
        let total2: i64 = self.hist_lra[rel_bin..].iter().map(|&c| i64::from(c)).sum();
        if total2 < 1 {
            return;
        }
        let percentile = |p: f64| {
            let target = (p * total2 as f64).round() as i64;
            let mut cum = 0i64;
            for b in rel_bin..BINS {
                cum += i64::from(self.hist_lra[b]);
                if cum >= target {
                    return HIST_BOTTOM + b as f64 * HIST_STEP;
                }
            }
            HIST_BOTTOM + (BINS - 1) as f64 * HIST_STEP
        };
        let range = (percentile(0.95) - percentile(0.10)).max(0.0);
        store(&self.readings.lra, range as f32);
    }
}

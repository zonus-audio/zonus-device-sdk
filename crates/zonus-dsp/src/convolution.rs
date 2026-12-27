//! Convolution with a long impulse response by uniformly partitioned overlap-save in the frequency
//! domain (W. G. Gardner, "Efficient convolution without input-output delay", 1995, and the uniform
//! partitioning of F. Wefers, "Partitioned convolution algorithms for real-time auralization", 2015).
//!
//! The response is cut into parts of `partition` samples, each transformed once at twice that length.
//! Every `partition` input samples, the last two parts' worth of input is transformed, pushed onto a
//! line of past spectra, and the line is multiplied with the parts' spectra and summed: one inverse
//! transform gives the next `partition` output samples. The latency is `partition` samples, and the
//! cost per sample grows with the response's length over `partition`, not with its length.
//!
//! `new` allocates and plans; `process` allocates nothing, takes no lock and works on blocks of any
//! length.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

pub struct Convolver {
    partition: usize,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    /// Each part of the response, transformed, already scaled by `1 / fft length`.
    parts: Vec<Vec<Complex<f32>>>,
    /// The input's last spectra, newest at `head`, as many as there are parts.
    line: Vec<Vec<Complex<f32>>>,
    head: usize,
    /// The previous part of input and the one being filled: the transform's window.
    window: Vec<f32>,
    filled: usize,
    /// The output being played out, `partition` samples.
    out: Vec<f32>,
    // Work buffers.
    time: Vec<f32>,
    sum: Vec<Complex<f32>>,
    scratch_f: Vec<Complex<f32>>,
    scratch_i: Vec<Complex<f32>>,
}

impl Convolver {
    /// A convolver for `response` with parts of `partition` samples (rounded up to a power of two,
    /// at least 16).
    pub fn new(response: &[f32], partition: usize) -> Self {
        let partition = partition.max(16).next_power_of_two();
        let n = 2 * partition;
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(n);
        let inverse = planner.plan_fft_inverse(n);
        let bins = n / 2 + 1;
        let count = response.len().div_ceil(partition).max(1);
        let scale = 1.0 / n as f32;
        let mut scratch_f = forward.make_scratch_vec();
        let mut time = vec![0.0f32; n];
        let parts = (0..count)
            .map(|p| {
                time.fill(0.0);
                let from = p * partition;
                let to = (from + partition).min(response.len());
                if from < to {
                    time[..to - from].copy_from_slice(&response[from..to]);
                }
                let mut spectrum = vec![Complex::default(); bins];
                forward
                    .process_with_scratch(&mut time, &mut spectrum, &mut scratch_f)
                    .expect("lengths from the plan");
                spectrum.iter_mut().for_each(|c| *c *= scale);
                spectrum
            })
            .collect();
        Self {
            partition,
            scratch_i: inverse.make_scratch_vec(),
            forward,
            inverse,
            parts,
            line: vec![vec![Complex::default(); bins]; count],
            head: 0,
            window: vec![0.0; n],
            filled: 0,
            out: vec![0.0; partition],
            time,
            sum: vec![Complex::default(); bins],
            scratch_f,
        }
    }

    /// The samples by which the output follows the input.
    pub fn latency(&self) -> usize {
        self.partition
    }

    pub fn partition(&self) -> usize {
        self.partition
    }

    /// Forget the input heard.
    pub fn reset(&mut self) {
        for s in &mut self.line {
            s.fill(Complex::default());
        }
        self.window.fill(0.0);
        self.out.fill(0.0);
        self.filled = 0;
    }

    /// `input` convolved into `output` (the same length), `latency()` samples late.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        let b = self.partition;
        for (x, y) in input.iter().zip(output.iter_mut()) {
            self.window[b + self.filled] = *x;
            *y = self.out[self.filled];
            self.filled += 1;
            if self.filled == b {
                self.filled = 0;
                self.step();
            }
        }
    }

    /// A part of input is complete: transform the window, convolve, and lay out the next output.
    fn step(&mut self) {
        let b = self.partition;
        let count = self.parts.len();
        self.head = (self.head + count - 1) % count;
        self.time.copy_from_slice(&self.window);
        self.forward
            .process_with_scratch(
                &mut self.time,
                &mut self.line[self.head],
                &mut self.scratch_f,
            )
            .expect("lengths from the plan");
        self.sum.fill(Complex::default());
        for (p, part) in self.parts.iter().enumerate() {
            let x = &self.line[(self.head + p) % count];
            for ((s, a), h) in self.sum.iter_mut().zip(x).zip(part) {
                *s += a * h;
            }
        }
        // A real signal's spectrum has no imaginary part at 0 and at the Nyquist bin; rounding gives
        // it one, which the inverse refuses.
        let last = self.sum.len() - 1;
        self.sum[0].im = 0.0;
        self.sum[last].im = 0.0;
        self.inverse
            .process_with_scratch(&mut self.sum, &mut self.time, &mut self.scratch_i)
            .expect("lengths from the plan");
        // Overlap-save: the second half is the valid one.
        self.out.copy_from_slice(&self.time[b..]);
        self.window.copy_within(b.., 0);
    }
}

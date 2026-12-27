//! DSP the Zonus app and its devices share, one implementation for both (the C++ `sdk/dsp`), each
//! block written from its published algorithm and tested against what the algorithm says it does.
//!
//! - [`loudness`]: the ITU-R BS.1770 / EBU R128 meter (momentary, short-term, integrated, loudness
//!   range), real-time safe.
//! - [`biquad`]: cookbook biquads, first-order sections, Butterworth cascades.
//! - [`svf`]: the topology-preserving state-variable filter.
//! - [`crossover`]: the fourth-order Linkwitz-Riley crossover.
//! - [`ballistics`]: peak and RMS envelope followers with a named time definition.
//! - [`delay_line`]: a fractional delay line read linearly (the C++ devices' arithmetic) or by
//!   Lagrange.
//! - [`oversample`]: half-band interpolation and decimation by two and four.
//! - [`window`]: the cosine-sum windows and Kaiser's.
//! - [`convolution`]: uniformly partitioned FFT convolution.
//! - [`contract`]: a multiply-add rounded as clang rounds the C++ devices' (fused where it fuses).
//! - [`click`]: the metronome's click, a sine burst under a squared decay.
//! - [`random`]: a 48-bit linear congruential generator, for the ports of the C++ devices that are
//!   random.
//!
//! Real time: every `process` here allocates nothing, takes no lock and touches no file; setting
//! up (`new`, `prepare`) may allocate.

#![allow(clippy::needless_range_loop)]

pub mod ballistics;
pub mod biquad;
pub mod click;
pub mod contract;
pub mod convolution;
pub mod crossover;
pub mod delay_line;
pub mod loudness;
pub mod oversample;
pub mod random;
pub mod svf;
pub mod window;

pub use click::ClickVoice;
pub use loudness::{LoudnessMeter, LoudnessReadings};
pub use random::Lcg48;

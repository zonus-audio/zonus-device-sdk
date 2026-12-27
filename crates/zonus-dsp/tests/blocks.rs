//! The delay line, the oversampler, the windows and the convolver against their definitions.

use zonus_dsp::convolution::Convolver;
use zonus_dsp::delay_line::FractionalDelayLine;
use zonus_dsp::oversample::{Decimator, HalfBand, Interpolator, round_trip_latency};
use zonus_dsp::window::Window;

fn noise(seed: u64, n: usize) -> Vec<f32> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 40) as f32 / (1u64 << 23) as f32) - 1.0
        })
        .collect()
}

#[test]
fn the_delay_line_reads_exactly_where_its_interpolation_is_exact() {
    let mut d = FractionalDelayLine::default();
    d.prepare(1, 64);
    // A cubic: linear reads are exact at whole delays, Lagrange's at any.
    let f = |t: f32| 0.001 * t * t * t - 0.02 * t * t + 0.3 * t;
    for i in 0..40 {
        d.write(0, f(i as f32));
    }
    let now = 39.0f32;
    let mut worst_cubic = 0.0f32;
    for delay in [0.0f32, 1.0, 5.25, 7.5, 12.875, 20.0] {
        let want = f(now - delay);
        worst_cubic = worst_cubic.max((d.read_cubic(0, delay) - want).abs());
        if delay.fract() == 0.0 {
            assert_eq!(d.read(0, delay), want, "a whole delay reads the sample");
        }
    }
    println!("Lagrange's worst error on a cubic: {worst_cubic:e}");
    assert!(worst_cubic < 1e-4);
    // A ramp, linearly: exact at any delay.
    let mut r = FractionalDelayLine::default();
    r.prepare(1, 64);
    for i in 0..40 {
        r.write(0, i as f32);
    }
    let got = r.read(0, 3.25);
    println!("a ramp 3.25 back: {got}");
    assert_eq!(got, 39.0 - 3.25);
}

#[test]
fn the_half_band_passes_the_band_and_stops_the_alias() {
    let db = |f: f64| 20.0 * HalfBand::response(f).log10();
    let (pass, stop) = (db(20_000.0 / 96_000.0), db(28_000.0 / 96_000.0));
    println!("20 kHz {pass:.3} dB, 28 kHz {stop:.1} dB");
    assert!(pass.abs() < 0.1);
    assert!(stop < -75.0);
}

/// A sine at `hz` up by `factor` and down again: the gain in dB and where an impulse comes out.
fn round_trip(factor: usize, hz: f64) -> (f64, usize) {
    let sr = 48_000.0;
    let (mut up, mut down) = (Interpolator::default(), Decimator::default());
    let mut frames = [[0.0f32; 2]; 4];
    let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
    for i in 0..48_000 {
        let x = (std::f64::consts::TAU * hz * i as f64 / sr).sin() as f32;
        up.process([x, x], &mut frames[..factor]);
        let y = down.process(&frames[..factor])[0];
        if i > 1000 {
            e_in += f64::from(x * x);
            e_out += f64::from(y * y);
        }
    }
    up.reset();
    down.reset();
    let mut peak = (0, 0.0f32);
    for i in 0..200 {
        let x = if i == 0 { 1.0 } else { 0.0 };
        up.process([x, x], &mut frames[..factor]);
        let y = down.process(&frames[..factor])[0];
        if y.abs() > peak.1 {
            peak = (i, y.abs());
        }
    }
    (10.0 * (e_out / e_in).log10(), peak.0)
}

#[test]
fn up_and_down_again_keeps_the_band_and_delays_by_the_filters_length() {
    for factor in [2, 4] {
        for hz in [1000.0, 15_000.0] {
            let (gain, at) = round_trip(factor, hz);
            let want = round_trip_latency(factor);
            println!(
                "x{factor} at {hz} Hz: {gain:.4} dB; an impulse out at {at}, the filters' delay {want}"
            );
            assert!(gain.abs() < 0.05, "x{factor} {hz} Hz");
            assert!((at as f64 - want).abs() <= 1.0, "x{factor}");
        }
    }
}

#[test]
fn the_interpolator_leaves_no_image_above_the_band() {
    // 15 kHz at 48 kHz, up by two: zeros between the samples mirror it about 24 kHz, to 33 kHz.
    let (sr, hz) = (48_000.0, 15_000.0);
    let mut up = Interpolator::default();
    let mut out = Vec::new();
    let mut frames = [[0.0f32; 2]; 2];
    for i in 0..8192 {
        let x = (std::f64::consts::TAU * hz * i as f64 / sr).sin() as f32;
        up.process([x, x], &mut frames);
        out.extend(frames.iter().map(|f| f[0]));
    }
    let dft = |f: f64| {
        let out = &out[1000..];
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (n, v) in out.iter().enumerate() {
            let w = Window::BlackmanHarris.at(n as f64 / (out.len() - 1) as f64);
            let a = std::f64::consts::TAU * f * n as f64 / (2.0 * sr);
            re += w * f64::from(*v) * a.cos();
            im -= w * f64::from(*v) * a.sin();
        }
        (re * re + im * im).sqrt()
    };
    let (tone, image) = (dft(hz), dft(sr - hz));
    let rejection = 20.0 * (image / tone).log10();
    println!("the image at 33 kHz, against the tone: {rejection:.1} dB");
    assert!(rejection < -70.0);
}

#[test]
fn the_windows_have_their_textbook_values() {
    let n = 4096;
    for (w, gain) in [
        (Window::Rectangular, 1.0),
        (Window::Hann, 0.5),
        (Window::Hamming, 0.54),
        (Window::Blackman, 0.42),
        (Window::BlackmanHarris, 0.35875),
        (Window::FlatTop, 0.215_578_95),
    ] {
        let g = w.coherent_gain(n, true);
        println!("{w:?}: coherent gain {g:.6}, want {gain}");
        assert!((g - gain).abs() < 1e-5, "{w:?}");
    }
    let mut s = [0.0f32; 9];
    Window::Hann.fill(&mut s, false);
    println!("Hann, 9 points, symmetric: {s:?}");
    assert_eq!((s[0], s[4], s[8]), (0.0, 1.0, 0.0));
    assert!(
        s.iter()
            .zip(s.iter().rev())
            .all(|(a, b)| (a - b).abs() < 1e-7)
    );
    let (mut p, mut q) = ([0.0f32; 8], [0.0f32; 9]);
    Window::Blackman.fill(&mut p, true);
    Window::Blackman.fill(&mut q, false);
    assert!(
        p.iter().zip(&q).all(|(a, b)| (a - b).abs() < 1e-7),
        "periodic is symmetric one longer"
    );
    let mut k = [0.0f32; 16];
    Window::Kaiser(0.0).fill(&mut k, false);
    assert!(
        k.iter().all(|v| (v - 1.0).abs() < 1e-7),
        "Kaiser at beta 0 is rectangular"
    );
    Window::Kaiser(8.0).fill(&mut k, false);
    let edge = 1.0 / zonus_dsp::window::bessel_i0(8.0);
    println!("Kaiser(8) edge {} (want {edge:.6})", k[0]);
    assert!((f64::from(k[0]) - edge).abs() < 1e-6);
}

fn direct(x: &[f32], h: &[f32]) -> Vec<f32> {
    (0..x.len())
        .map(|n| {
            (0..h.len().min(n + 1))
                .map(|k| f64::from(h[k]) * f64::from(x[n - k]))
                .sum::<f64>() as f32
        })
        .collect()
}

#[test]
fn partitioned_convolution_is_direct_convolution_a_partition_late() {
    let (x, h) = (noise(1, 6000), noise(2, 1500));
    let want = direct(&x, &h);
    for (partition, block) in [(64, 64), (64, 37), (256, 1), (128, 500)] {
        let mut c = Convolver::new(&h, partition);
        let lat = c.latency();
        let mut got = vec![0.0f32; x.len()];
        for (xi, yi) in x.chunks(block).zip(got.chunks_mut(block)) {
            c.process(xi, yi);
        }
        let worst = (lat..x.len())
            .map(|n| (got[n] - want[n - lat]).abs())
            .fold(0.0f32, f32::max);
        let peak = want.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let early = got[..lat].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        println!(
            "partition {partition}, blocks of {block}: latency {lat}, worst error {worst:e} against a peak {peak:.2}, before the latency {early}"
        );
        assert_eq!(lat, partition);
        assert!(worst < 1e-4 * peak, "partition {partition}");
        assert_eq!(early, 0.0);
    }
}

#[test]
fn convolution_allocates_nothing_while_it_runs() {
    let h = noise(3, 3000);
    let mut c = Convolver::new(&h, 128);
    let x = noise(4, 512);
    let mut y = vec![0.0f32; 512];
    c.process(&x, &mut y);
    let before = crate::allocations();
    for _ in 0..20 {
        c.process(&x, &mut y);
    }
    let made = crate::allocations() - before;
    println!("allocations over 20 blocks: {made}");
    assert_eq!(made, 0);
}

#[test]
fn a_click_is_a_sine_under_a_squared_decay_of_its_length_and_a_new_one_replaces_it() {
    use zonus_dsp::ClickVoice;
    let mut v = ClickVoice::default();
    v.prepare(48000.0);
    v.start(1000.0, 0.5, 40.0);
    // 40 ms at 48 kHz is 1920 samples, then silence.
    let mut out = vec![0.0f32; 2000];
    let before = crate::allocations();
    out.iter_mut().for_each(|s| *s = v.next_sample());
    assert_eq!(crate::allocations(), before, "a click allocates nothing");
    let last = out.iter().rposition(|s| *s != 0.0).unwrap();
    assert!(
        last < 1920 && out[1920..].iter().all(|s| *s == 0.0),
        "ends at {last}"
    );
    assert!(!v.is_active());
    // Each sample is the gain, the envelope squared and the sine, as the C++ computes it.
    for (i, s) in out.iter().enumerate().take(1920) {
        let env = (1920 - i) as f32 / 1920.0;
        let phase = (0..i).fold(0.0f64, |p, _| {
            p + 2.0 * std::f64::consts::PI * 1000.0 / 48000.0
        });
        let expected = 0.5 * env * env * phase.sin() as f32;
        assert_eq!(
            s.to_bits(),
            expected.to_bits(),
            "sample {i}: {s} against {expected}"
        );
    }
    // Monophonic: a second start restarts the phase and the envelope from the top.
    v.start(1000.0, 0.5, 40.0);
    let first = v.next_sample();
    let second = v.next_sample();
    assert_eq!((first, second.to_bits()), (0.0, out[1].to_bits()));
    v.stop();
    assert_eq!(v.next_sample(), 0.0);
    // Under a sample long, one sample still sounds; a rate of 0 is 44.1 kHz.
    v.prepare(0.0);
    v.start(1000.0, 1.0, 0.001);
    assert!(v.is_active());
    v.next_sample();
    assert!(!v.is_active());
}

#[test]
fn the_generator_repeats_by_its_seed() {
    use zonus_dsp::Lcg48;
    // The seed is the state as given: x1 = 11, x2 = 11 * a + 11.
    let mut r = Lcg48::new(0);
    assert_eq!(r.next_int(), 0, "11 >> 16");
    let x2 = (11i64 * 0x5DEE_CE66D + 11) & 0xFFFF_FFFF_FFFF;
    assert_eq!(r.next_int(), (x2 >> 16) as i32);
    // A draw below n scales the top bits: never n, and the same draw as next_int's.
    let mut a = Lcg48::new(42);
    let mut b = Lcg48::new(42);
    for _ in 0..10_000 {
        let raw = a.next_int() as u32;
        let below = b.next_int_below(7);
        assert_eq!(below, ((u64::from(raw) * 7) >> 32) as i32);
        assert!((0..7).contains(&below));
    }
}

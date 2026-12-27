//! The loudness meter: the C++ app's own checks (`Tests_MixerStrip`), real-time safety, and every
//! reading equal, bit for bit, to the C++ meter's on five signals (`loudness_reference.txt`, made by
//! `scripts/loudness-reference.sh` from the zonus checkout's `sdk/dsp/LoudnessMeter.cpp`).

use zonus_dsp::LoudnessMeter;

/// A stereo sine of `amp` at 1 kHz, identical channels, `blocks` blocks of 512 at 48 kHz.
fn sine_meter(amp: f32, blocks: usize) -> LoudnessMeter {
    let mut lm = LoudnessMeter::new();
    lm.prepare(48000.0);
    let mut b = vec![0f32; 512];
    let (mut ph, inc) = (0.0f64, 2.0 * std::f64::consts::PI * 1000.0 / 48000.0);
    for _ in 0..blocks {
        for s in b.iter_mut() {
            *s = amp * ph.sin() as f32;
            ph += inc;
        }
        lm.process(&[&b, &b], 512);
    }
    lm
}

#[test]
fn level_scaling_is_monotonic_and_calibrated_in_lu() {
    // From Tests_MixerStrip: 200 blocks (2.1 s) fill the 400 ms window.
    let quiet = sine_meter(0.05, 200).momentary_lufs();
    let loud = sine_meter(0.5, 200).momentary_lufs();
    println!(
        "0.05 -> {quiet} LUFS, 0.5 -> {loud} LUFS, difference {}",
        loud - quiet
    );
    assert!(loud > quiet, "louder reads louder");
    assert!((loud - quiet - 20.0).abs() < 0.5, "10x amplitude is +20 LU");
    assert!(
        loud > -12.0 && loud < 2.0,
        "a 0.5 stereo 1 kHz sine sits in a sane range: {loud}"
    );
}

#[test]
fn silence_keeps_integrated_at_the_floor() {
    let mut lm = LoudnessMeter::new();
    let z = vec![0f32; 512];
    for _ in 0..100 {
        lm.process(&[&z, &z], 512);
    }
    assert!(lm.integrated_lufs() <= -70.0, "{}", lm.integrated_lufs());
}

#[test]
fn a_steady_level_has_a_small_range_and_max_holds_the_peak() {
    // 400 blocks (4.3 s) fill the 3 s window.
    let lm = sine_meter(0.3, 400);
    println!(
        "LRA {} LU, momentary {} max {}",
        lm.loudness_range(),
        lm.momentary_lufs(),
        lm.max_momentary()
    );
    assert!(lm.loudness_range() < 1.5);
    assert!(lm.max_momentary() >= lm.momentary_lufs() - 0.1);
}

#[test]
fn a_block_allocates_nothing_and_a_reset_from_another_thread_lands_at_the_next() {
    let mut lm = sine_meter(0.3, 400);
    let readings = lm.readings().clone();
    let b: Vec<f32> = (0..512).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
    std::thread::scope(|s| {
        s.spawn(|| readings.reset_integrated()).join().unwrap();
    });
    assert!(
        lm.integrated_lufs() > -70.0,
        "a reset waits for the next block"
    );
    let before = crate::allocations();
    for _ in 0..50 {
        lm.process(&[&b, &b], 512);
    }
    let made = crate::allocations() - before;
    assert_eq!(made, 0, "process allocated {made} times");
    // After the reset the gated readings are those of the new signal alone: a fresh meter's, on
    // the same blocks (the filters' state differs, so to a few hundredths).
    let mut fresh = LoudnessMeter::new();
    for _ in 0..50 {
        fresh.process(&[&b, &b], 512);
    }
    println!(
        "after the reset: integrated {} max {} (fresh: {} {})",
        lm.integrated_lufs(),
        lm.max_momentary(),
        fresh.integrated_lufs(),
        fresh.max_momentary()
    );
    assert!((lm.integrated_lufs() - fresh.integrated_lufs()).abs() < 0.05);
    assert!((lm.max_momentary() - fresh.max_momentary()).abs() < 0.05);
}

// ---- the C++ meter's readings ----

struct Lcg(u32);

impl Lcg {
    fn new() -> Self {
        Lcg(0x2545F491)
    }

    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / 16777216.0 * 2.0 - 1.0
    }
}

fn sine(amp: f64, hz: f64, n: i64, sr: f64) -> f32 {
    (amp * (std::f64::consts::TAU * hz * n as f64 / sr).sin()) as f32
}

fn readings(m: &LoudnessMeter) -> [f32; 6] {
    [
        m.momentary_lufs(),
        m.short_term_lufs(),
        m.integrated_lufs(),
        m.max_momentary(),
        m.max_short_term(),
        m.loudness_range(),
    ]
}

/// The same run as `tools/loudness-reference/main.cpp`: a line per 10 blocks and one at the end.
#[allow(clippy::too_many_arguments)] // the C++ run's own parameters
fn run(
    name: &str,
    sr: f64,
    channels: usize,
    block: usize,
    frames: i64,
    mut generate: impl FnMut(i64, usize) -> f32,
    reset_at: Option<i64>,
    out: &mut Vec<(String, usize, [f32; 6])>,
) {
    let mut m = LoudnessMeter::new();
    m.prepare(sr);
    let mut buf = vec![vec![0f32; block]; channels];
    let mut b = 0usize;
    let mut start = 0i64;
    while start < frames {
        let n = (block as i64).min(frames - start) as usize;
        for i in 0..n {
            for (c, ch) in buf.iter_mut().enumerate() {
                ch[i] = generate(start + i as i64, c);
            }
        }
        if reset_at == Some(start) {
            m.reset_integrated();
        }
        let refs: Vec<&[f32]> = buf.iter().map(|c| &c[..n]).collect();
        m.process(&refs, n);
        if b % 10 == 9 {
            out.push((name.into(), b, readings(&m)));
        }
        start += block as i64;
        b += 1;
    }
    out.push((name.into(), b, readings(&m)));
}

#[test]
fn every_reading_is_the_cpp_meters_bit_for_bit() {
    const LEVELS: [f32; 5] = [0.5, 0.05, 0.3, 0.01, 0.4];
    let mut ours = Vec::new();
    run(
        "sine-1k",
        48000.0,
        2,
        512,
        48000 * 5,
        |n, _| sine(0.5, 1000.0, n, 48000.0),
        None,
        &mut ours,
    );
    let mut r = Lcg::new();
    run(
        "steps",
        48000.0,
        2,
        333,
        48000 * 10,
        |n, _| LEVELS[((n / 96000) % 5) as usize] * r.next(),
        None,
        &mut ours,
    );
    run(
        "gate",
        48000.0,
        2,
        480,
        48000 * 7,
        |n, c| {
            if n < 48000 * 3 {
                return 0.0;
            }
            let s = sine(0.25, 440.0, n, 48000.0);
            if c == 0 { s } else { 0.5 * s }
        },
        None,
        &mut ours,
    );
    run(
        "mono-44k",
        44100.0,
        1,
        441,
        44100 * 4,
        |n, _| sine(0.3, 997.0, n, 44100.0),
        None,
        &mut ours,
    );
    let mut r = Lcg::new();
    run(
        "reset",
        48000.0,
        2,
        512,
        48000 * 8,
        |n, _| {
            if n < 48000 * 4 {
                LEVELS[((n / 96000) % 5) as usize] * r.next()
            } else {
                sine(0.2, 220.0, n, 48000.0)
            }
        },
        Some(48000 * 4), // a block boundary (375 blocks of 512)
        &mut ours,
    );

    let reference = include_str!("loudness_reference.txt");
    let theirs: Vec<(String, usize, [f32; 6])> = reference
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let mut v = [0f32; 6];
            for (k, x) in v.iter_mut().enumerate() {
                *x = f32::from_bits(u32::from_str_radix(f[2 + k], 16).unwrap());
            }
            (f[0].to_string(), f[1].parse().unwrap(), v)
        })
        .collect();
    assert_eq!(ours.len(), theirs.len(), "as many readings as the C++ run");
    let names = [
        "momentary",
        "short-term",
        "integrated",
        "max momentary",
        "max short-term",
        "LRA",
    ];
    let mut differ = Vec::new();
    for (o, t) in ours.iter().zip(&theirs) {
        assert_eq!((&o.0, o.1), (&t.0, t.1), "the same case and block");
        for ((name, a), b) in names.iter().zip(o.2).zip(t.2) {
            if a.to_bits() != b.to_bits() {
                differ.push(format!("{} block {} {name}: ours {a} C++ {b}", o.0, o.1));
            }
        }
    }
    let last = |name: &str| theirs.iter().rev().find(|t| t.0 == name).unwrap().2;
    println!(
        "C++ at the end: steps {:?}, gate {:?}, reset {:?}",
        last("steps"),
        last("gate"),
        last("reset")
    );
    assert!(
        differ.is_empty(),
        "{} of {} readings differ:\n{}",
        differ.len(),
        ours.len() * 6,
        differ[..differ.len().min(20)].join("\n")
    );
}

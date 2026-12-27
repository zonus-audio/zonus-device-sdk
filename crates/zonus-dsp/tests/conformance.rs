//! The meter against the norm rather than against the C++ class: BS.1770's K-weighting
//! coefficients, and EBU Tech 3341 (loudness) and Tech 3342 (loudness range) conformance tests
//! for stereo, with their signals made here: 1 kHz sines at the given dBFS peak on both channels.

use zonus_dsp::LoudnessMeter;
use zonus_dsp::loudness::k_weighting;

/// BS.1770-4's table at 48 kHz: stage 1 (the shelf) and stage 2 (the high-pass), `[b0, b1, b2,
/// a1, a2]` with a0 = 1.
const SHELF_48K: [f64; 5] = [
    1.53512485958697,
    -2.69169618940638,
    1.19839281085285,
    -1.69065929318241,
    0.73248077421585,
];
const HIGH_PASS_48K: [f64; 5] = [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621];

#[test]
fn the_filters_are_bs1770s_at_48_khz() {
    let k = k_weighting(48000.0);
    for (name, ours, norm) in [
        ("shelf", k.shelf, SHELF_48K),
        ("high-pass", k.high_pass, HIGH_PASS_48K),
    ] {
        for (i, (a, b)) in ours.iter().zip(norm).enumerate() {
            assert!(
                (a - b).abs() < 1e-13,
                "{name} coefficient {i}: ours {a}, BS.1770 {b}"
            );
        }
    }
}

/// Stereo 1 kHz sine segments `(dBFS peak, seconds)` through a meter at `rate`, in blocks of 512.
fn meter(rate: f64, segments: &[(f64, f64)]) -> LoudnessMeter {
    let mut m = LoudnessMeter::new();
    m.prepare(rate);
    let mut buf = vec![0f32; 512];
    let mut n: u64 = 0;
    for &(dbfs, seconds) in segments {
        let amp = 10f64.powf(dbfs / 20.0);
        let mut left = (seconds * rate).round() as u64;
        while left > 0 {
            let len = left.min(512) as usize;
            for s in buf[..len].iter_mut() {
                *s = (amp * (std::f64::consts::TAU * 1000.0 * n as f64 / rate).sin()) as f32;
                n += 1;
            }
            m.process(&[&buf[..len], &buf[..len]], len);
            left -= len as u64;
        }
    }
    m
}

fn near(what: &str, got: f32, want: f64, tolerance: f64) {
    println!("{what}: {got} (want {want} ± {tolerance})");
    assert!(
        (f64::from(got) - want).abs() <= tolerance,
        "{what}: {got}, want {want} ± {tolerance}"
    );
}

const RATES: [f64; 3] = [44100.0, 48000.0, 96000.0];

#[test]
fn a_full_scale_half_sine_reads_its_textbook_loudness() {
    // A stereo 1 kHz sine of peak 0.5 (-6.02 dBFS): -6.02 LUFS.
    for rate in RATES {
        let m = meter(rate, &[(20.0 * 0.5f64.log10(), 5.0)]);
        near(
            &format!("{rate} Hz momentary"),
            m.momentary_lufs(),
            -6.02,
            0.02,
        );
    }
}

#[test]
fn tech_3341_cases_1_and_2_steady_tones() {
    for rate in RATES {
        for level in [-23.0, -33.0] {
            let m = meter(rate, &[(level, 20.0)]);
            let at = format!("{rate} Hz, {level} dBFS");
            near(&format!("{at}: momentary"), m.momentary_lufs(), level, 0.1);
            near(
                &format!("{at}: short-term"),
                m.short_term_lufs(),
                level,
                0.1,
            );
            near(
                &format!("{at}: integrated"),
                m.integrated_lufs(),
                level,
                0.1,
            );
        }
    }
}

#[test]
fn tech_3341_cases_3_to_5_the_gates() {
    for rate in RATES {
        // 3: the relative gate drops the -36 dBFS ends.
        let m = meter(rate, &[(-36.0, 10.0), (-23.0, 60.0), (-36.0, 10.0)]);
        near(
            &format!("{rate} Hz case 3: integrated"),
            m.integrated_lufs(),
            -23.0,
            0.1,
        );
        // 4: the absolute gate drops the -72 dBFS ends, the relative gate the -36.
        let m = meter(
            rate,
            &[
                (-72.0, 10.0),
                (-36.0, 10.0),
                (-23.0, 60.0),
                (-36.0, 10.0),
                (-72.0, 10.0),
            ],
        );
        near(
            &format!("{rate} Hz case 4: integrated"),
            m.integrated_lufs(),
            -23.0,
            0.1,
        );
        // 5: nothing gated; the mean of the energies.
        let m = meter(rate, &[(-26.0, 20.0), (-20.0, 20.1), (-26.0, 20.0)]);
        near(
            &format!("{rate} Hz case 5: integrated"),
            m.integrated_lufs(),
            -23.0,
            0.1,
        );
    }
}

#[test]
fn tech_3342_cases_1_to_4_the_loudness_range() {
    let cases: [(&[(f64, f64)], f64); 4] = [
        (&[(-20.0, 20.0), (-30.0, 20.0)], 10.0),
        (&[(-20.0, 20.0), (-15.0, 20.0)], 5.0),
        (&[(-40.0, 20.0), (-20.0, 20.0)], 20.0),
        (
            &[
                (-50.0, 20.0),
                (-35.0, 20.0),
                (-20.0, 20.0),
                (-35.0, 20.0),
                (-50.0, 20.0),
            ],
            15.0,
        ),
    ];
    for rate in [48000.0, 96000.0] {
        for (k, (segments, lra)) in cases.iter().enumerate() {
            let m = meter(rate, segments);
            near(
                &format!("{rate} Hz case {}: LRA", k + 1),
                m.loudness_range(),
                *lra,
                1.0,
            );
        }
    }
}

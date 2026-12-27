//! The filters against what their formulas say: gains at the frequencies the designs promise, and
//! the running filter against its own computed response.

use zonus_dsp::ballistics::{Ballistics, Detector, Time};
use zonus_dsp::biquad::{BUTTERWORTH_Q, Biquad, Cascade, Coefficients};
use zonus_dsp::crossover::LinkwitzRiley4;
use zonus_dsp::svf::Svf;

const SR: f64 = 48_000.0;

fn db(x: f64) -> f64 {
    20.0 * x.log10()
}

/// A sine at `hz` through `f`: the output's RMS over the input's, in dB, after a second to settle.
fn measured_db(hz: f64, mut f: impl FnMut(f32) -> f32) -> f64 {
    let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
    for i in 0..(2 * SR as usize) {
        let x = (std::f64::consts::TAU * hz * i as f64 / SR).sin() as f32;
        let y = f(x);
        if i >= SR as usize {
            e_in += f64::from(x * x);
            e_out += f64::from(y * y);
        }
    }
    10.0 * (e_out / e_in).log10()
}

#[test]
fn the_cookbook_designs_reach_their_gains() {
    let lp = Coefficients::low_pass(SR, 1000.0, BUTTERWORTH_Q);
    let bp = Coefficients::band_pass(SR, 1000.0, 2.0);
    let notch = Coefficients::notch(SR, 1000.0, 2.0);
    let ap = Coefficients::all_pass(SR, 1000.0, 0.8);
    let low = Coefficients::low_shelf(SR, 200.0, BUTTERWORTH_Q, 6.0);
    let peak = Coefficients::peak(SR, 1000.0, 1.0, -9.0);
    let high = Coefficients::high_shelf(SR, 5000.0, BUTTERWORTH_Q, 4.0);
    let g = |c: &Coefficients, hz| db(c.magnitude(SR, hz));
    let rows = [
        ("low pass at the cutoff", g(&lp, 1000.0), -3.0103, 0.01),
        ("low pass at DC", g(&lp, 1.0), 0.0, 0.001),
        ("band pass at the centre", g(&bp, 1000.0), 0.0, 0.001),
        ("all pass at 100 Hz", g(&ap, 100.0), 0.0, 0.001),
        ("all pass at 10 kHz", g(&ap, 10_000.0), 0.0, 0.001),
        ("low shelf at 20 Hz", g(&low, 20.0), 6.0, 0.1),
        ("low shelf at its corner", g(&low, 200.0), 3.0, 0.2),
        ("low shelf at 5 kHz", g(&low, 5000.0), 0.0, 0.1),
        ("peak at the centre", g(&peak, 1000.0), -9.0, 0.05),
        ("high shelf at 18 kHz", g(&high, 18_000.0), 4.0, 0.2),
    ];
    for (what, got, want, tol) in rows {
        println!("{what:<28} {got:>9.4} dB, want {want} +- {tol}");
        assert!((got - want).abs() < tol, "{what}");
    }
    let n = g(&notch, 1000.0);
    println!("notch at the centre {n:.1} dB");
    assert!(n < -60.0);
    let phase = ap.phase(SR, 1000.0);
    println!("all pass phase at the centre {phase:.4} rad");
    assert!((phase.abs() - std::f64::consts::PI).abs() < 1e-3);
}

#[test]
fn the_first_order_sections_are_minus_3_db_and_quarter_turn_at_the_corner() {
    let lp = Coefficients::low_pass_1(SR, 2000.0);
    let hp = Coefficients::high_pass_1(SR, 2000.0);
    let ap = Coefficients::all_pass_1(SR, 2000.0);
    let (l, h, a, p) = (
        db(lp.magnitude(SR, 2000.0)),
        db(hp.magnitude(SR, 2000.0)),
        db(ap.magnitude(SR, 300.0)),
        ap.phase(SR, 2000.0),
    );
    println!("lp {l:.4} dB, hp {h:.4} dB, ap {a:.5} dB, ap phase {p:.4}");
    assert!((l + 3.0103).abs() < 0.01 && (h + 3.0103).abs() < 0.01);
    assert!(a.abs() < 1e-4);
    assert!((p + std::f64::consts::FRAC_PI_2).abs() < 1e-3);
    assert!(
        db(lp.magnitude(SR, 23_900.0)) < -40.0,
        "a zero at the Nyquist"
    );
}

#[test]
fn a_running_biquad_has_the_response_its_coefficients_say() {
    for (name, c, hz) in [
        ("low pass", Coefficients::low_pass(SR, 800.0, 3.0), 800.0),
        ("peak", Coefficients::peak(SR, 3000.0, 2.0, 8.0), 3000.0),
        (
            "high shelf",
            Coefficients::high_shelf(SR, 4000.0, 0.7, -6.0),
            9000.0,
        ),
    ] {
        let mut f = Biquad::new(c);
        let (got, want) = (measured_db(hz, |x| f.process(x)), db(c.magnitude(SR, hz)));
        println!("{name} at {hz} Hz: ran {got:.4} dB, computed {want:.4} dB");
        assert!((got - want).abs() < 0.01, "{name}");
    }
}

#[test]
fn butterworth_cascades_are_the_bilinear_transform_of_the_analog_prototype() {
    let qs: Vec<f64> = Cascade::butterworth_qs(4).collect();
    let q3: Vec<f64> = Cascade::butterworth_qs(3).collect();
    let q5: Vec<f64> = Cascade::butterworth_qs(5).collect();
    println!("Qs: order 3 {q3:?}, 4 {qs:?}, 5 {q5:?}");
    assert!((qs[0] - 0.541_196).abs() < 1e-5 && (qs[1] - 1.306_563).abs() < 1e-5);
    assert!((q3[0] - 1.0).abs() < 1e-9);
    assert!((q5[0] - 0.618_034).abs() < 1e-5 && (q5[1] - 1.618_034).abs() < 1e-5);
    // The bilinear transform maps the analog Butterworth exactly: |H(f)|² = 1 / (1 + (t/tc)^(2n)),
    // t = tan(π f / fs). A low pass at 500 Hz and the high pass its mirror, (tc/t) in place of (t/tc).
    let warp = |f: f64| (std::f64::consts::PI * f / SR).tan();
    let analog = |f: f64, n: usize, high: bool| {
        let r = warp(f) / warp(500.0);
        let r = if high { 1.0 / r } else { r };
        -10.0 * (1.0 + r.powi(2 * n as i32)).log10()
    };
    for order in 1..=8 {
        let lp = Cascade::butterworth_low_pass(SR, 500.0, order);
        let hp = Cascade::butterworth_high_pass(SR, 500.0, order);
        assert_eq!(lp.sections(), order.div_ceil(2));
        let mut worst = 0.0f64;
        for f in [50.0, 250.0, 500.0, 707.0, 1000.0, 2000.0, 4000.0] {
            for (c, high) in [(&lp, false), (&hp, true)] {
                let want = analog(f, order, high);
                if want > -100.0 {
                    worst = worst.max((db(c.magnitude(SR, f)) - want).abs());
                }
            }
        }
        println!(
            "order {order}: {} sections, lp {:.4} dB at the cutoff, 4 kHz {:.2} dB; worst against the analog prototype {worst:.5} dB",
            lp.sections(),
            db(lp.magnitude(SR, 500.0)),
            db(lp.magnitude(SR, 4000.0))
        );
        assert!(worst < 0.01, "order {order}");
    }
    let mut c = Cascade::butterworth_low_pass(SR, 1000.0, 6);
    let want = db(c.magnitude(SR, 1500.0));
    let got = measured_db(1500.0, |x| c.process(x));
    println!("order 6 run at 1.5 kHz {got:.3} dB, computed {want:.3}");
    assert!((got - want).abs() < 0.02);
}

#[test]
fn the_svf_has_its_resonance_at_the_cutoff_in_every_output() {
    let (hz, q) = (1000.0, 2.0);
    let run = |pick: fn(&zonus_dsp::svf::SvfOut, f32) -> f32, at: f64| {
        let mut f = Svf::default();
        f.set(SR, hz, q);
        let k = f.k();
        measured_db(at, |x| pick(&f.process(x), k))
    };
    let lp = run(|o, _| o.low, hz);
    let hp = run(|o, _| o.high, hz);
    let bp = run(|o, k| o.band_normalised(k), hz);
    let notch = run(|o, _| o.notch(), hz);
    let ap_low = run(|o, k| o.all_pass(k), 200.0);
    let ap_high = run(|o, k| o.all_pass(k), 6000.0);
    let lp_dc = run(|o, _| o.low, 20.0);
    println!(
        "Q 2 at 1 kHz: low {lp:.3}, high {hp:.3}, band (normalised) {bp:.3}, notch {notch:.1} dB; all pass {ap_low:.4} / {ap_high:.4} dB; low at 20 Hz {lp_dc:.4} dB"
    );
    let q_db = db(q);
    assert!(
        (lp - q_db).abs() < 0.02 && (hp - q_db).abs() < 0.02,
        "the gain at the cutoff is Q"
    );
    assert!(bp.abs() < 0.02);
    assert!(notch < -40.0);
    assert!(ap_low.abs() < 0.01 && ap_high.abs() < 0.01);
    assert!(lp_dc.abs() < 0.01);
}

#[test]
fn the_linkwitz_riley_bands_are_minus_6_db_at_the_crossover_and_sum_flat() {
    let band = |high: bool, hz: f64| {
        let mut x = LinkwitzRiley4::default();
        x.set(SR, 800.0);
        measured_db(hz, |v| {
            let (l, h) = x.process(v);
            if high { h } else { l }
        })
    };
    let (l, h) = (band(false, 800.0), band(true, 800.0));
    println!("at the crossover: low {l:.3} dB, high {h:.3} dB");
    assert!((l + 6.0206).abs() < 0.02 && (h + 6.0206).abs() < 0.02);
    for hz in [50.0, 400.0, 800.0, 1600.0, 12_000.0] {
        let mut x = LinkwitzRiley4::default();
        x.set(SR, 800.0);
        let sum = measured_db(hz, |v| x.all_pass(v));
        println!("low + high at {hz} Hz: {sum:.4} dB");
        assert!(sum.abs() < 0.01);
    }
}

#[test]
fn the_ballistics_reach_their_fraction_at_their_time() {
    for (time, fraction) in [
        (Time::Constant, 1.0 - (-1.0f64).exp()),
        (Time::Settle(0.99), 0.99),
    ] {
        let mut b = Ballistics::default();
        b.set(SR, 10.0, 100.0, time, Detector::Peak);
        let attack = (0.010 * SR) as usize;
        let mut v = 0.0;
        for _ in 0..attack {
            v = b.process(1.0);
        }
        let release = (0.100 * SR) as usize;
        let mut r = 0.0;
        for _ in 0..release {
            r = b.process(0.0);
        }
        // The release falls from where the attack got to.
        let want_r = f64::from(v) * (1.0 - fraction);
        println!(
            "{time:?}: after the attack {v:.5} (want {fraction:.5}), after the release {r:.5} (want {want_r:.5})"
        );
        assert!((f64::from(v) - fraction).abs() < 2e-4);
        assert!((f64::from(r) - want_r).abs() < 2e-4);
    }
    let mut rms = Ballistics::default();
    rms.set(SR, 5.0, 5.0, Time::Constant, Detector::Rms);
    let mut v = 0.0;
    for i in 0..48_000 {
        v = rms.process(0.5 * (std::f64::consts::TAU * 1000.0 * i as f64 / SR).sin() as f32);
    }
    println!(
        "the RMS of a 0.5 sine: {v:.4} (want {:.4})",
        0.5 / 2f64.sqrt()
    );
    assert!((f64::from(v) - 0.5 / 2f64.sqrt()).abs() < 0.01);
}

#[test]
fn coefficients_designed_in_f32_are_the_f64_design_to_single_precision() {
    // The cookbook's peak at 1 kHz, Q 1, +6 dB, 48 kHz, in both precisions.
    let (sr, f, q, a) = (48_000.0f64, 1000.0f64, 1.0f64, 10f64.powf(6.0 / 40.0));
    let w = std::f64::consts::TAU * f / sr;
    let alpha = w.sin() / (2.0 * q);
    let d = Coefficients::peak(sr, f, q, 6.0).as_array();
    let (w32, alpha32, a32) = (w as f32, alpha as f32, a as f32);
    let s = Coefficients::from_f32(
        [1.0 + alpha32 * a32, -2.0 * w32.cos(), 1.0 - alpha32 * a32],
        [1.0 + alpha32 / a32, -2.0 * w32.cos(), 1.0 - alpha32 / a32],
    )
    .as_array();
    let worst = d
        .iter()
        .zip(&s)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max);
    println!("f64 {d:?}\nf32 {s:?}\nworst {worst:e}");
    assert!(worst < 1e-6, "{worst}");
}

//! `bypass/1`: the host bypasses the device and from the next `process` call on its audio passes
//! as it came, while the processor's bypassed path (`Processor::process_bypassed`, the C++
//! `processBlockBypassed`) runs in place of `process`. Driven through the testkit's host, as the
//! other feature tests are. Each test prints what it compares.

use std::cell::RefCell;

use zonus_device_sdk::{Block, DeviceDef, ParamSpec, Processor, param_id};
use zonus_device_testkit::ParamEvent;

use super::state_nodes::{instance, library};

const RATE: f64 = 48_000.0;
const MAX: u32 = 256;

thread_local! {
    /// What each bypassed piece was told: (frames, the plain values as of the piece), in order.
    static BYPASSED: RefCell<Vec<(usize, Vec<f64>)>> = const { RefCell::new(Vec::new()) };
}

/// Scales by its gain when it runs, and records every bypassed piece: the two paths a device
/// takes through a block.
struct Recorder;

impl Processor for Recorder {
    fn process(&mut self, block: &mut Block, params: &[f64]) {
        let g = params[0] as f32;
        block.each_channel(|ch| ch.iter_mut().for_each(|s| *s *= g));
    }

    fn process_bypassed(&mut self, block: &mut Block, params: &[f64]) {
        // The audio passes as it came; this is what the device keeps running through the bypass.
        BYPASSED.with_borrow_mut(|b| b.push((block.frames(), params.to_vec())));
    }
}

static PARAMS: [ParamSpec; 1] = [ParamSpec::float("gain", "Gain", 0.0, 15.8489, 1.0)];
pub static DEF: DeviceDef = DeviceDef {
    id: "testbypass",
    name: "Test Bypass",
    category: "Utility",
    features: &["audio-effect", "stereo"],
    params: &PARAMS,
    create: || Box::new(Recorder),
    ..DeviceDef::DEFAULTS
};

/// Two channels of the same ramp, so a piece's frames and values can be told apart from the
/// audio.
fn input() -> Vec<Vec<f32>> {
    vec![
        (0..128).map(|i| i as f32 / 128.0).collect(),
        (0..128).map(|i| -(i as f32) / 128.0).collect(),
    ]
}

#[test]
fn the_default_hook_passes_the_audio_through_and_unbypassing_resumes_process() {
    // `testgain`'s Scale overrides nothing: the default bypassed path does nothing and the SDK
    // passes the audio as it came, bit for bit.
    let lib = library();
    let mut i = instance(&lib, "testgain");
    i.activate(RATE, MAX);
    let gain = param_id("gain");
    i.set_values(&[(gain, 0.5)]);
    let x = input();
    let normal = i.process_events(&x, &[], &[], &[]);
    assert_ne!(normal, x, "the normal path runs and scales");
    assert!(i.set_bypassed(true), "the SDK plugin offers bypass/1");
    let out = i.process_events(&x, &[], &[], &[]);
    assert_eq!(out, x, "bypassed, the audio passes as it came");
    assert!(i.set_bypassed(false));
    let out = i.process_events(&x, &[], &[], &[]);
    assert_eq!(out, normal, "un-bypassed, process runs again as before");
    println!("default hook: through, and back to the normal path");
}

#[test]
fn the_bypassed_path_runs_once_per_piece_with_the_pieces_values() {
    let lib = library();
    let mut i = instance(&lib, "testbypass");
    i.activate(RATE, MAX);
    let gain = param_id("gain");
    i.set_values(&[(gain, 0.25)]);
    assert!(i.set_bypassed(true));
    BYPASSED.with_borrow_mut(Vec::clear);
    // A parameter event splits the block: two bypassed pieces, each told the values as of it.
    let events = [ParamEvent {
        time: 64,
        id: gain,
        value: 0.75,
    }];
    let x = input();
    let out = i.process_events(&x, &events, &[], &[]);
    let seen = BYPASSED.with_borrow(|b| b.clone());
    println!("bypassed pieces: {seen:?}");
    assert_eq!(seen.len(), 2, "one bypassed piece per split");
    assert_eq!(seen[0], (64, vec![0.25]), "the piece before the event");
    assert_eq!(seen[1], (64, vec![0.75]), "the piece after it");
    assert_eq!(out, x, "the audio passes as it came, unscaled");
}

#[test]
fn get_answers_what_set_wrote() {
    // The extension straight from the factory, as a host queries it: `get` answers what `set`
    // wrote, and a fresh plugin starts un-bypassed.
    let index = super::DEFS
        .iter()
        .position(|d| d.id == "testbypass")
        .expect("the bypass device is exported") as u32;
    let (p, _h) = super::create_device(index, "testbypass");
    unsafe {
        let get = |id: &[u8]| ((*p).get_extension.unwrap())(p, id.as_ptr().cast());
        let b = &*(get(zonus_clap_ext::id::BYPASS.to_bytes_with_nul())
            as *const zonus_clap_ext::clap_plugin_zonus_bypass_t);
        assert!(!(b.get.unwrap())(p), "a fresh plugin is not bypassed");
        (b.set.unwrap())(p, true);
        assert!((b.get.unwrap())(p));
        (b.set.unwrap())(p, false);
        assert!(!(b.get.unwrap())(p));
        println!("get: false, true, false as set");
        ((*p).destroy.unwrap())(p);
    }
}

#[test]
fn bypass_survives_deactivate_and_is_not_part_of_the_state() {
    // The flag waits for the next process call; it is the host's, not the device's state, so it
    // survives a deactivate/activate round and never appears in the saved state.
    let lib = library();
    let mut i = instance(&lib, "testbypass");
    i.activate(RATE, MAX);
    let x = input();
    let before = i.save_state();
    assert!(i.set_bypassed(true));
    let out = i.process_events(&x, &[], &[], &[]);
    assert_eq!(out, x, "bypassed");
    i.deactivate();
    i.activate(RATE, MAX);
    let out = i.process_events(&x, &[], &[], &[]);
    assert_eq!(out, x, "still bypassed after the round trip");
    assert_eq!(
        i.save_state(),
        before,
        "the state holds no bypass: the flag is the host's"
    );
    assert!(i.set_bypassed(false));
    println!("the flag is the host's: it survives, the state does not carry it");
}

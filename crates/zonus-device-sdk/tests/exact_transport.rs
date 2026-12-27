//! `transport/1`: the position a piece is told is the host's unrounded `double` when the host offers
//! it for the call, and the CLAP transport's fixed-point beats otherwise (another DAW, or a struct
//! the host did not write for this call). Each test prints the numbers it compares.

use std::cell::UnsafeCell;
use std::ffi::{CStr, c_char, c_void};

use zonus_clap_ext::{clap_host_zonus_transport_t, clap_zonus_transport_t};
use zonus_clap_sys::*;
use zonus_device_testkit::{Library, ParamEvent};

use super::{DEFS, Events, SEEN, param_event, run_with};

const RATE: f64 = 48_000.0;
const BPM: f64 = 128.0;

/// The block the arpeggiator's finding was at: sample 112128 at 128 BPM and 48 kHz, where the
/// fixed-point beats decode about 9e-12 low.
fn block_start_beats() -> f64 {
    112_128.0 / RATE * BPM / 60.0
}

fn fixed(beats: f64) -> clap_beattime {
    (beats * CLAP_BEATTIME_FACTOR as f64).round() as clap_beattime
}

fn decoded(beats: f64) -> f64 {
    fixed(beats) as f64 / CLAP_BEATTIME_FACTOR as f64
}

/// A host that offers `transport/1` (or not), with the struct it hands out. `clap` first, so the
/// host pointer is this struct's.
#[repr(C)]
struct ExactHost {
    clap: clap_host_t,
    offers: bool,
    exact: UnsafeCell<clap_zonus_transport_t>,
}

unsafe extern "C" fn no_request(_: *const clap_host_t) {}

unsafe extern "C" fn get_extension(h: *const clap_host_t, id: *const c_char) -> *const c_void {
    let me = unsafe { &*((*h).host_data as *const ExactHost) };
    let id = unsafe { CStr::from_ptr(id) };
    if me.offers && id == zonus_clap_ext::id::TRANSPORT {
        std::ptr::from_ref(&TRANSPORT).cast()
    } else {
        std::ptr::null()
    }
}

static TRANSPORT: clap_host_zonus_transport_t = clap_host_zonus_transport_t {
    get: Some(transport_get),
};

unsafe extern "C" fn transport_get(h: *const clap_host_t) -> *const clap_zonus_transport_t {
    unsafe { (*((*h).host_data as *const ExactHost)).exact.get() }
}

fn exact_host(offers: bool) -> Box<ExactHost> {
    let mut h = Box::new(ExactHost {
        clap: clap_host_t {
            clap_version: CLAP_VERSION,
            host_data: std::ptr::null_mut(),
            name: c"exact".as_ptr(),
            vendor: c"".as_ptr(),
            url: c"".as_ptr(),
            version: c"".as_ptr(),
            get_extension: Some(get_extension),
            request_restart: Some(no_request),
            request_process: Some(no_request),
            request_callback: Some(no_request),
        },
        offers,
        // As the spec says a host starts it: no call's steady time can match a struct never written.
        exact: UnsafeCell::new(clap_zonus_transport_t {
            steady_time: i64::MIN,
            ..Default::default()
        }),
    });
    h.clap.host_data = (&raw mut *h).cast();
    h
}

/// The test gain on `host`, initialised (where the extension is asked for) and activated.
fn create_on(host: &ExactHost) -> *const clap_plugin_t {
    zonus_device_sdk::init(&DEFS);
    let f = unsafe { zonus_device_sdk::clap_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr().cast()) }
        as *const clap_plugin_factory_t;
    unsafe {
        let f = &*f;
        let d = &*(f.get_plugin_descriptor.unwrap())(f, 0);
        let p = (f.create_plugin.unwrap())(f, &host.clap, d.id);
        assert!(!p.is_null());
        assert!(((*p).init.unwrap())(p));
        assert!(((*p).activate.unwrap())(p, RATE, 1, 480));
        p
    }
}

fn transport_at(beats: f64) -> clap_event_transport_t {
    let mut t: clap_event_transport_t = unsafe { std::mem::zeroed() };
    t.flags =
        CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_BEATS_TIMELINE | CLAP_TRANSPORT_IS_PLAYING;
    t.tempo = BPM;
    t.song_pos_beats = fixed(beats);
    t
}

/// The positions the pieces of one 480-frame block (split at frame 240) were told.
fn positions(p: *const clap_plugin_t, t: &clap_event_transport_t) -> Vec<f64> {
    SEEN.with_borrow_mut(Vec::clear);
    // `run_with` gives the call steady time 0.
    run_with(p, &Events(vec![param_event(240, 1.0)]), 480, Some(t));
    SEEN.with_borrow(|s| s.iter().map(|x| x.position).collect())
}

#[test]
fn the_hosts_exact_position_is_what_a_piece_is_told_when_it_offers_one() {
    let x = block_start_beats();
    let host = exact_host(true);
    let p = create_on(&host);
    // SAFETY: the device reads the struct only inside `process`, which is not running.
    unsafe {
        *host.exact.get() = clap_zonus_transport_t {
            steady_time: 0,
            song_pos_beats: x,
            ..Default::default()
        };
    }
    let seen = positions(p, &transport_at(x));
    let second = x + 240.0 / RATE * BPM / 60.0;
    println!(
        "exact {x:.17} ({:#018x}), fixed point decodes {:.17} ({:+e}); told {:.17} ({:#018x}), \
         second piece {:.17} (want {second:.17})",
        x.to_bits(),
        decoded(x),
        decoded(x) - x,
        seen[0],
        seen[0].to_bits(),
        seen[1],
    );
    assert_ne!(
        decoded(x).to_bits(),
        x.to_bits(),
        "the case must be one fixed point loses"
    );
    assert_eq!(seen.len(), 2);
    assert_eq!(
        seen[0].to_bits(),
        x.to_bits(),
        "the host's double, to the bit"
    );
    assert_eq!(
        seen[1].to_bits(),
        second.to_bits(),
        "the next piece moves on from it"
    );
    unsafe { ((*p).destroy.unwrap())(p) };
}

#[test]
fn without_the_extension_or_with_a_stale_struct_the_clap_transport_is_read() {
    let x = block_start_beats();
    let want = decoded(x);
    // Another DAW: no `transport/1` at all.
    let other = exact_host(false);
    let p = create_on(&other);
    let seen = positions(p, &transport_at(x));
    println!(
        "no extension: told {:.17} ({:#018x}), fixed point decodes {want:.17} ({:#018x}), exact {x:.17}",
        seen[0],
        seen[0].to_bits(),
        want.to_bits()
    );
    assert_eq!(seen[0].to_bits(), want.to_bits());
    unsafe { ((*p).destroy.unwrap())(p) };

    // Offered, but written for another call (steady time 7, the call's is 0): not used.
    let host = exact_host(true);
    let p = create_on(&host);
    unsafe {
        *host.exact.get() = clap_zonus_transport_t {
            steady_time: 7,
            song_pos_beats: x + 1.0,
            ..Default::default()
        };
    }
    let seen = positions(p, &transport_at(x));
    println!(
        "stale struct (steady time 7, call 0, beats {:.17}): told {:.17}, fixed point decodes {want:.17}",
        x + 1.0,
        seen[0]
    );
    assert_eq!(seen[0].to_bits(), want.to_bits());

    // No transport in the call: no position, whatever the struct says.
    unsafe { (*host.exact.get()).steady_time = 0 };
    SEEN.with_borrow_mut(Vec::clear);
    run_with(p, &Events(vec![]), 480, None);
    let none = SEEN.with_borrow(|s| s[0]);
    println!("no transport in the call: told {none:?}");
    assert!(none.position.is_nan() && none.tempo == 0.0);
    unsafe { ((*p).destroy.unwrap())(p) };
}

#[test]
fn the_test_hosts_exact_transport_reaches_the_device_and_its_default_does_not() {
    let x = block_start_beats();
    let lib = Library::from_entry(&crate::clap_entry).unwrap();
    let id = zonus_device_sdk::plugin_id("testgain");
    let mut told = Vec::new();
    for exact in [true, false] {
        let mut i = if exact {
            lib.create_with_exact_transport(&id).unwrap()
        } else {
            lib.create(&id).unwrap()
        };
        i.activate(RATE, 480);
        i.set_tempo(BPM);
        i.set_transport(x, true);
        SEEN.with_borrow_mut(Vec::clear);
        i.process(&[vec![0.0; 480], vec![0.0; 480]], &[] as &[ParamEvent]);
        let p = SEEN.with_borrow(|s| s[0].position);
        println!(
            "testkit host, exact transport {exact}: told {p:.17} ({:#018x}); exact {x:.17}, fixed point {:.17}",
            p.to_bits(),
            decoded(x)
        );
        told.push(p);
    }
    assert_eq!(told[0].to_bits(), x.to_bits());
    assert_eq!(told[1].to_bits(), decoded(x).to_bits());
}

/// One 480-frame block with steady time `steady_time`, the transport `t` and the raw events
/// `events` (sorted by time); the positions its pieces were told.
fn process_raw(
    p: *const clap_plugin_t,
    steady_time: i64,
    t: &clap_event_transport_t,
    events: &[*const clap_event_header_t],
) -> Vec<f64> {
    struct Raw<'a>(&'a [*const clap_event_header_t]);
    unsafe extern "C" fn size(l: *const clap_input_events_t) -> u32 {
        let raw = unsafe { &*((*l).ctx as *const Raw) };
        raw.0.len() as u32
    }
    unsafe extern "C" fn get(l: *const clap_input_events_t, i: u32) -> *const clap_event_header_t {
        unsafe { (*((*l).ctx as *const Raw)).0[i as usize] }
    }
    let raw = Raw(events);
    let list = clap_input_events_t {
        ctx: std::ptr::from_ref(&raw) as *mut c_void,
        size: Some(size),
        get: Some(get),
    };
    let mut input: Vec<Vec<f32>> = vec![vec![0.0; 480]; 2];
    let mut output: Vec<Vec<f32>> = vec![vec![0.0; 480]; 2];
    let mut inp: Vec<*mut f32> = input.iter_mut().map(|c| c.as_mut_ptr()).collect();
    let mut outp: Vec<*mut f32> = output.iter_mut().map(|c| c.as_mut_ptr()).collect();
    let buffer = |ptrs: &mut Vec<*mut f32>| clap_audio_buffer_t {
        data32: ptrs.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: 2,
        latency: 0,
        constant_mask: 0,
    };
    let ib = buffer(&mut inp);
    let mut ob = buffer(&mut outp);
    let pr = clap_process_t {
        steady_time,
        frames_count: 480,
        transport: t,
        audio_inputs: &ib,
        audio_outputs: &mut ob,
        audio_inputs_count: 1,
        audio_outputs_count: 1,
        in_events: &list,
        out_events: std::ptr::null(),
    };
    SEEN.with_borrow_mut(Vec::clear);
    unsafe { ((*p).process.unwrap())(p, &pr) };
    SEEN.with_borrow(|s| s.iter().map(|x| x.position).collect())
}

#[test]
fn a_struct_the_host_never_wrote_is_not_read() {
    // Offered, never written: the host's INT64_MIN, against a call at steady time 0.
    let x = block_start_beats();
    let host = exact_host(true);
    let p = create_on(&host);
    let written = unsafe { (*host.exact.get()).steady_time };
    let seen = process_raw(p, 0, &transport_at(x), &[]);
    println!(
        "never written (struct steady time {written}, call 0): told {:.17} ({:#018x}), fixed point \
         decodes {:.17} ({:#018x}), exact {x:.17}",
        seen[0],
        seen[0].to_bits(),
        decoded(x),
        decoded(x).to_bits()
    );
    assert_eq!(written, i64::MIN);
    assert_eq!(seen[0].to_bits(), decoded(x).to_bits());
    unsafe { ((*p).destroy.unwrap())(p) };
}

#[test]
fn a_call_with_no_steady_time_reads_the_clap_transport_even_when_the_struct_says_minus_one() {
    // CLAP lets a call carry steady time -1 (none). A struct that says -1 too must not match it.
    let x = block_start_beats();
    let host = exact_host(true);
    let p = create_on(&host);
    unsafe {
        *host.exact.get() = clap_zonus_transport_t {
            steady_time: -1,
            song_pos_beats: x,
            ..Default::default()
        };
    }
    let seen = process_raw(p, -1, &transport_at(x), &[]);
    println!(
        "call and struct at steady time -1 (struct beats {x:.17}): told {:.17} ({:#018x}), fixed \
         point decodes {:.17} ({:#018x})",
        seen[0],
        seen[0].to_bits(),
        decoded(x),
        decoded(x).to_bits()
    );
    assert_eq!(seen[0].to_bits(), decoded(x).to_bits());
    unsafe { ((*p).destroy.unwrap())(p) };
}

#[test]
fn a_transport_event_in_the_list_is_read_as_clap_gives_it_never_from_the_struct() {
    // The struct is current for the call (steady time 0, beats x), and the list holds a locate at
    // frame 100 to y. The first piece is told x exactly; the second y's fixed point, not the struct.
    let x = block_start_beats();
    let y = x + 27.0;
    let host = exact_host(true);
    let p = create_on(&host);
    unsafe {
        *host.exact.get() = clap_zonus_transport_t {
            steady_time: 0,
            song_pos_beats: x,
            ..Default::default()
        };
    }
    let mut located = transport_at(y);
    located.header = clap_event_header_t {
        size: size_of::<clap_event_transport_t>() as u32,
        time: 100,
        space_id: CLAP_CORE_EVENT_SPACE_ID,
        type_: CLAP_EVENT_TRANSPORT as u16,
        flags: 0,
    };
    let seen = process_raw(p, 0, &transport_at(x), &[&raw const located.header]);
    println!(
        "struct {x:.17}; event at frame 100 to {y:.17}, fixed point {:.17} ({:#018x}); told {:.17} \
         then {:.17} ({:#018x})",
        decoded(y),
        decoded(y).to_bits(),
        seen[0],
        seen[1],
        seen[1].to_bits()
    );
    assert_ne!(
        decoded(y).to_bits(),
        y.to_bits(),
        "the case must be one fixed point loses"
    );
    assert_eq!(seen.len(), 2);
    assert_eq!(
        seen[0].to_bits(),
        x.to_bits(),
        "the call's own transport: the struct"
    );
    assert_eq!(
        seen[1].to_bits(),
        decoded(y).to_bits(),
        "the event's own position, as CLAP gives it"
    );
    unsafe { ((*p).destroy.unwrap())(p) };
}

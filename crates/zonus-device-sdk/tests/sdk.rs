//! The plugin layer driven as a host drives it, through the C ABI, with a device of its own.

use std::ffi::{CStr, c_void};

use std::sync::Mutex;
use zonus_clap_sys::*;

use zonus_device_sdk::{
    Block, DeviceDef, EditorContext, EditorFactory, EditorHandle, ParamSpec, Parent, Processor,
    Transport, param_id,
};

struct Scale;

thread_local! {
    /// What each piece the device ran was told of the transport. Per thread: the tests run side by
    /// side, and a test processes on its own thread.
    static SEEN: std::cell::RefCell<Vec<Transport>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// The signals the device was given, in order.
    static SIGNALS: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The values each activation primed the device with.
    static PRIMED: std::cell::RefCell<Vec<Vec<f64>>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Processor for Scale {
    fn signal(&mut self, n: u32) {
        SIGNALS.with_borrow_mut(|s| s.push(n));
    }

    fn prime(&mut self, params: &[f64]) {
        PRIMED.with_borrow_mut(|s| s.push(params.to_vec()));
    }

    fn process(&mut self, block: &mut Block, params: &[f64]) {
        assert_eq!(
            block.position_beats().is_some(),
            block.transport().position.is_finite()
        );
        SEEN.with_borrow_mut(|s| s.push(block.transport()));
        let g = params[0] as f32;
        block.each_channel(|ch| ch.iter_mut().for_each(|s| *s *= g));
    }
}

static PARAMS: [ParamSpec; 1] = [ParamSpec::float("gain", "Gain", 0.0, 15.8489, 1.0)
    .with_step(0.0001)
    .with_skew_centre(1.0)];
static DEF: DeviceDef = DeviceDef {
    id: "testgain",
    name: "Test Gain",
    category: "Utility",
    features: &["audio-effect", "utility", "stereo"],
    params: &PARAMS,
    create: || Box::new(Scale),
    ..DeviceDef::DEFAULTS
};

/// An editor that opens nothing and keeps the context it was given, to edit through.
struct FakeEditor;
static OPENED: Mutex<Option<EditorContext>> = Mutex::new(None);

impl EditorFactory for FakeEditor {
    fn size(&self) -> (u32, u32) {
        (240, 95)
    }
    fn open(
        &self,
        context: EditorContext,
        _: Parent,
        size: (u32, u32),
    ) -> Result<Box<dyn EditorHandle>, String> {
        assert_eq!(size, (240, 95));
        *OPENED.lock().unwrap() = Some(context);
        struct Handle;
        impl EditorHandle for Handle {
            fn resize(&mut self, _: u32, _: u32) {}
            fn show(&mut self) {}
            fn hide(&mut self) {}
        }
        Ok(Box::new(Handle))
    }
}
static FAKE: FakeEditor = FakeEditor;

static EDIT_DEF: DeviceDef = DeviceDef {
    id: "testedit",
    name: "Test Edit",
    category: "Utility",
    features: &["audio-effect", "stereo"],
    params: &PARAMS,
    create: || Box::new(Scale),
    editor: Some(&FAKE),
    ..DeviceDef::DEFAULTS
};
static DEFS: [&DeviceDef; 9] = [
    &DEF,
    &EDIT_DEF,
    &features::DEF,
    &features::ALLOC_DEF,
    &handover::DEF,
    &handover::STRESS_DEF,
    &state_nodes::DEF,
    &handover::SLOW_DEF,
    &bypass::DEF,
];
zonus_device_sdk::export_devices!(&DEFS);

#[global_allocator]
static GUARD: zonus_device_sdk::rt_guard::RtGuardAlloc = zonus_device_sdk::rt_guard::RtGuardAlloc;

mod bypass;
mod exact_transport;
mod features;
mod handover;
mod state_nodes;

#[test]
fn ids_are_the_cpp_bundles_fnv_of_the_key() {
    // FNV-1a 32 of "gain", computed independently of the implementation.
    let mut h: u32 = 2166136261;
    for b in b"gain" {
        h = (h ^ *b as u32).wrapping_mul(16777619);
    }
    println!("param_id(gain) = {:#010x}", param_id("gain"));
    assert_eq!(param_id("gain"), h);
}

#[test]
fn the_skew_is_the_contracts() {
    // `gain [0.0000..15.8489 step 0.0001 skew 0.2509]` in DeviceContract.inc.
    let k = PARAMS[0].skew();
    println!("skew = {k:.4}");
    assert!((k - 0.2509).abs() < 5e-5);
    assert!(
        (PARAMS[0].to_norm(1.0) - 0.5).abs() < 1e-12,
        "unity at the middle of the travel"
    );
    assert!((PARAMS[0].from_norm(0.5) - 1.0).abs() < 1e-12);
    assert_eq!(
        PARAMS[0].sanitise(99.0),
        15.8489f32 as f64,
        "held as an f32"
    );
}

struct Host(clap_host_t);

fn host() -> Host {
    Host(clap_host_t {
        clap_version: CLAP_VERSION,
        host_data: std::ptr::null_mut(),
        name: c"test".as_ptr(),
        vendor: c"".as_ptr(),
        url: c"".as_ptr(),
        version: c"".as_ptr(),
        get_extension: Some(no_extension),
        request_restart: Some(no_request),
        request_process: Some(no_request),
        request_callback: Some(no_request),
    })
}

unsafe extern "C" fn no_extension(
    _: *const clap_host_t,
    _: *const std::ffi::c_char,
) -> *const c_void {
    std::ptr::null()
}

unsafe extern "C" fn no_request(_: *const clap_host_t) {}

fn create() -> (*const clap_plugin_t, Host) {
    create_device(0, "testgain")
}

fn create_device(index: u32, id: &str) -> (*const clap_plugin_t, Host) {
    zonus_device_sdk::init(&DEFS);
    let h = host();
    let f = unsafe { zonus_device_sdk::clap_factory(CLAP_PLUGIN_FACTORY_ID.as_ptr().cast()) }
        as *const clap_plugin_factory_t;
    let f = unsafe { &*f };
    unsafe {
        assert_eq!((f.get_plugin_count.unwrap())(f), DEFS.len() as u32);
        let d = &*(f.get_plugin_descriptor.unwrap())(f, index);
        assert_eq!(
            CStr::from_ptr(d.id).to_str().unwrap(),
            zonus_device_sdk::plugin_id(id)
        );
        let p = (f.create_plugin.unwrap())(f, &h.0, d.id);
        assert!(!p.is_null());
        ((*p).init.unwrap())(p);
        (p, h)
    }
}

struct Events(Vec<clap_event_param_value_t>);

fn run(p: *const clap_plugin_t, events: &Events, frames: u32) -> Vec<Vec<f32>> {
    run_with(p, events, frames, None)
}

fn run_with(
    p: *const clap_plugin_t,
    events: &Events,
    frames: u32,
    transport: Option<&clap_event_transport_t>,
) -> Vec<Vec<f32>> {
    unsafe extern "C" fn size(l: *const clap_input_events_t) -> u32 {
        unsafe { (*((*l).ctx as *const Events)).0.len() as u32 }
    }
    unsafe extern "C" fn get(l: *const clap_input_events_t, i: u32) -> *const clap_event_header_t {
        unsafe { &(&(*((*l).ctx as *const Events)).0)[i as usize].header }
    }
    let list = clap_input_events_t {
        ctx: std::ptr::from_ref(events) as *mut c_void,
        size: Some(size),
        get: Some(get),
    };
    let mut input: Vec<Vec<f32>> = vec![vec![1.0; frames as usize]; 2];
    let mut output: Vec<Vec<f32>> = vec![vec![0.0; frames as usize]; 2];
    let mut inp: Vec<*mut f32> = input.iter_mut().map(|c| c.as_mut_ptr()).collect();
    let mut outp: Vec<*mut f32> = output.iter_mut().map(|c| c.as_mut_ptr()).collect();
    let ib = clap_audio_buffer_t {
        data32: inp.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: 2,
        latency: 0,
        constant_mask: 0,
    };
    let mut ob = clap_audio_buffer_t {
        data32: outp.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: 2,
        latency: 0,
        constant_mask: 0,
    };
    let pr = clap_process_t {
        steady_time: 0,
        frames_count: frames,
        transport: transport.map_or(std::ptr::null(), std::ptr::from_ref),
        audio_inputs: &ib,
        audio_outputs: &mut ob,
        audio_inputs_count: 1,
        audio_outputs_count: 1,
        in_events: &list,
        out_events: std::ptr::null(),
    };
    unsafe { ((*p).process.unwrap())(p, &pr) };
    output
}

fn param_event(time: u32, value: f64) -> clap_event_param_value_t {
    clap_event_param_value_t {
        header: clap_event_header_t {
            size: size_of::<clap_event_param_value_t>() as u32,
            time,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_PARAM_VALUE as u16,
            flags: 0,
        },
        param_id: param_id("gain"),
        cookie: std::ptr::null_mut(),
        note_id: -1,
        port_index: -1,
        channel: -1,
        key: -1,
        value,
    }
}

#[test]
fn a_piece_knows_where_it_begins_in_the_song_and_whether_the_transport_runs() {
    let (p, _h) = create();
    unsafe { ((*p).activate.unwrap())(p, 48000.0, 1, 480) };
    // 120 BPM from beat 8, running; a parameter event splits the block at 240 frames, 5 ms, which
    // is a hundredth of a beat at that tempo.
    let mut t: clap_event_transport_t = unsafe { std::mem::zeroed() };
    t.flags =
        CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_BEATS_TIMELINE | CLAP_TRANSPORT_IS_PLAYING;
    t.tempo = 120.0;
    t.song_pos_beats = 8 * CLAP_BEATTIME_FACTOR;
    t.flags |= CLAP_TRANSPORT_HAS_TIME_SIGNATURE;
    t.tsig_num = 6;
    t.tsig_denom = 8;
    SEEN.with_borrow_mut(Vec::clear);
    run_with(
        p,
        &Events(vec![param_event(240, 0.5), param_event(360, 0.5)]),
        480,
        Some(&t),
    );
    let seen = SEEN.with_borrow(Vec::clone);
    println!("{seen:?}");
    assert_eq!(seen.len(), 3);
    assert_eq!(
        seen[0],
        Transport {
            tempo: 120.0,
            position: 8.0,
            playing: true,
            signature: Some((6, 8)),
        }
    );
    // Each piece moves the last one's position on by its own length, seconds first and then beats:
    // the C++ bundle's play-head, bit for bit (a position worked out from the block's start in one
    // step can differ from it in the last bits, and a metronome's click moves a sample on that).
    let mut expected = 8.0f64;
    for (piece, frames) in seen[1..].iter().zip([240.0f64, 120.0]) {
        expected += frames / 48000.0 * 120.0 / 60.0;
        assert_eq!(piece.position.to_bits(), expected.to_bits(), "{piece:?}");
        assert!(piece.playing && piece.signature == Some((6, 8)));
    }
    // Stopped, the position stays where the block began, in every piece.
    t.flags &= !CLAP_TRANSPORT_IS_PLAYING;
    SEEN.with_borrow_mut(Vec::clear);
    run_with(p, &Events(vec![param_event(240, 0.5)]), 480, Some(&t));
    assert!(
        SEEN.with_borrow(|s| s.iter().all(|x| x.position == 8.0 && !x.playing)),
        "{:?}",
        SEEN.with_borrow(Vec::clone)
    );
    // No transport: no tempo, no position, no signature, stopped.
    SEEN.with_borrow_mut(Vec::clear);
    run(p, &Events(vec![]), 480);
    let none = SEEN.with_borrow(|s| s[0]);
    assert!(
        none.tempo == 0.0 && none.position.is_nan() && !none.playing && none.signature.is_none(),
        "{none:?}"
    );
    unsafe { ((*p).destroy.unwrap())(p) };
}

#[test]
fn a_transport_event_inside_a_block_is_where_the_next_piece_begins() {
    let (p, _h) = create();
    unsafe { ((*p).activate.unwrap())(p, 48000.0, 1, 480) };
    let mut t: clap_event_transport_t = unsafe { std::mem::zeroed() };
    t.flags =
        CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_BEATS_TIMELINE | CLAP_TRANSPORT_IS_PLAYING;
    t.tempo = 120.0;
    t.song_pos_beats = 8 * CLAP_BEATTIME_FACTOR;
    // A locate at frame 100 to beat 32 at 90 BPM in 3/4, given as an event of the list.
    let mut located = t;
    located.header = clap_event_header_t {
        size: size_of::<clap_event_transport_t>() as u32,
        time: 100,
        space_id: CLAP_CORE_EVENT_SPACE_ID,
        type_: CLAP_EVENT_TRANSPORT as u16,
        flags: 0,
    };
    located.flags |= CLAP_TRANSPORT_HAS_TIME_SIGNATURE;
    located.tempo = 90.0;
    located.song_pos_beats = 32 * CLAP_BEATTIME_FACTOR;
    located.tsig_num = 3;
    located.tsig_denom = 4;
    struct Mixed([*const clap_event_header_t; 1]);
    unsafe extern "C" fn size(_: *const clap_input_events_t) -> u32 {
        1
    }
    unsafe extern "C" fn get(l: *const clap_input_events_t, i: u32) -> *const clap_event_header_t {
        unsafe { (*((*l).ctx as *const Mixed)).0[i as usize] }
    }
    let events = Mixed([&raw const located.header]);
    let list = clap_input_events_t {
        ctx: std::ptr::from_ref(&events) as *mut c_void,
        size: Some(size),
        get: Some(get),
    };
    let mut input: Vec<Vec<f32>> = vec![vec![1.0; 480]; 2];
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
        steady_time: 0,
        frames_count: 480,
        transport: &t,
        audio_inputs: &ib,
        audio_outputs: &mut ob,
        audio_inputs_count: 1,
        audio_outputs_count: 1,
        in_events: &list,
        out_events: std::ptr::null(),
    };
    SEEN.with_borrow_mut(Vec::clear);
    unsafe { ((*p).process.unwrap())(p, &pr) };
    let seen = SEEN.with_borrow(Vec::clone);
    println!("{seen:?}");
    assert_eq!(seen.len(), 2);
    assert_eq!(
        (seen[0].position, seen[0].tempo, seen[0].signature),
        (8.0, 120.0, None)
    );
    assert_eq!(
        (seen[1].position, seen[1].tempo, seen[1].signature),
        (32.0, 90.0, Some((3, 4)))
    );
    unsafe { ((*p).destroy.unwrap())(p) };
}

#[test]
fn a_parameter_event_lands_on_its_own_sample() {
    let (p, _h) = create();
    unsafe { ((*p).activate.unwrap())(p, 48000.0, 1, 256) };
    let out = run(p, &Events(vec![param_event(100, 0.5)]), 256);
    println!("out[99] = {}, out[100] = {}", out[0][99], out[0][100]);
    assert!(
        out[0][..100]
            .iter()
            .all(|s| f64::from(*s) == PARAMS[0].default),
        "unity until the event"
    );
    assert!(out[0][100..].iter().all(|s| *s == 0.5) && out[1][100..].iter().all(|s| *s == 0.5));
    unsafe { ((*p).destroy.unwrap())(p) };
}

#[test]
fn state_and_keys_go_through_the_extensions() {
    let (p, _h) = create();
    unsafe {
        let get = |id: &[u8]| ((*p).get_extension.unwrap())(p, id.as_ptr().cast());
        let params = &*(get(CLAP_EXT_PARAMS) as *const clap_plugin_params_t);
        assert_eq!((params.count.unwrap())(p), 1);
        let mut info: clap_param_info_t = std::mem::zeroed();
        assert!((params.get_info.unwrap())(p, 0, &mut info));
        assert_eq!(info.id, param_id("gain"));
        assert_eq!(
            (info.min_value, info.max_value, info.default_value),
            (0.0, 15.8489f32 as f64, 1.0)
        );

        let keys = &*(get(zonus_clap_ext::id::PARAM_KEYS.to_bytes_with_nul())
            as *const zonus_clap_ext::clap_plugin_zonus_param_keys_t);
        assert_eq!(
            CStr::from_ptr((keys.key.unwrap())(p, info.id))
                .to_str()
                .unwrap(),
            "gain"
        );
        let mut id = 0;
        assert!((keys.find.unwrap())(p, c"gain".as_ptr(), &mut id) && id == info.id);
        assert!(!(keys.find.unwrap())(p, c"nope".as_ptr(), &mut id));

        let dev = &*(get(zonus_clap_ext::id::DEVICE.to_bytes_with_nul())
            as *const zonus_clap_ext::clap_plugin_zonus_device_t);
        assert_eq!(
            CStr::from_ptr((dev.persistent_id.unwrap())(p))
                .to_str()
                .unwrap(),
            "testgain"
        );
        ((*p).destroy.unwrap())(p);
    }
}

unsafe extern "C" fn collect(
    l: *const clap_output_events_t,
    e: *const clap_event_header_t,
) -> bool {
    // SAFETY: ctx is the Vec of the test below; the header says how long the event is.
    unsafe {
        let out = &mut *((*l).ctx as *mut Vec<(u16, u32, f64)>);
        let h = &*e;
        out.push(match h.type_ as u32 {
            t if t == CLAP_EVENT_PARAM_VALUE => {
                let v = &*(e as *const clap_event_param_value_t);
                (h.type_, v.param_id, v.value)
            }
            _ => (
                h.type_,
                (*(e as *const clap_event_param_gesture_t)).param_id,
                0.0,
            ),
        });
    }
    true
}

#[test]
fn an_editor_edit_reaches_the_host_as_a_gesture_with_its_value() {
    let (p, _h) = create_device(1, "testedit");
    unsafe {
        let get = |id: &[u8]| ((*p).get_extension.unwrap())(p, id.as_ptr().cast());
        let gui = &*(get(CLAP_EXT_GUI) as *const clap_plugin_gui_t);
        let api: &[u8] = if cfg!(target_os = "macos") {
            CLAP_WINDOW_API_COCOA
        } else if cfg!(target_os = "windows") {
            CLAP_WINDOW_API_WIN32
        } else {
            CLAP_WINDOW_API_X11
        };
        assert!(
            !(gui.is_api_supported.unwrap())(p, api.as_ptr().cast(), true),
            "embedded only"
        );
        assert!((gui.create.unwrap())(p, api.as_ptr().cast(), false));
        let (mut w, mut h) = (0, 0);
        assert!((gui.get_size.unwrap())(p, &mut w, &mut h) && (w, h) == (240, 95));
        let mut window: clap_window_t = std::mem::zeroed();
        window.api = api.as_ptr().cast();
        window.__bindgen_anon_1.ptr = 8 as *mut c_void;
        assert!((gui.set_parent.unwrap())(p, &window));
    }
    let ctx = OPENED
        .lock()
        .unwrap()
        .take()
        .expect("the factory opened the editor");
    assert_eq!(ctx.index_of("gain"), Some(0));
    ctx.begin(0);
    ctx.set(0, 99.0);
    ctx.end(0);
    assert_eq!(
        ctx.value(0),
        15.8489f32 as f64,
        "the editor's value is rounded into the range at once"
    );

    let mut events: Vec<(u16, u32, f64)> = Vec::new();
    let out = clap_output_events_t {
        ctx: (&raw mut events).cast(),
        try_push: Some(collect),
    };
    let none = clap_input_events_t {
        ctx: std::ptr::null_mut(),
        size: None,
        get: None,
    };
    unsafe {
        let params = &*(((*p).get_extension.unwrap())(p, CLAP_EXT_PARAMS.as_ptr().cast())
            as *const clap_plugin_params_t);
        (params.flush.unwrap())(p, &none, &out);
        // Said once: a second flush has nothing to add.
        (params.flush.unwrap())(p, &none, &out);
    }

    // The output reaches the editor while it watches, and only then.
    assert_eq!(ctx.sample_rate(), None, "not activated yet");
    unsafe { ((*p).activate.unwrap())(p, 48000.0, 1, 64) };
    let primed = PRIMED.with_borrow(|s| s.clone());
    println!("primed with {primed:?}");
    assert_eq!(
        primed,
        [vec![15.8489f32 as f64]],
        "activation primes the device with the values held then"
    );
    assert_eq!(ctx.sample_rate(), Some(48000.0));
    let mut seen = [0.0f32; 4];
    run(p, &Events(Vec::new()), 16);
    assert_eq!(ctx.output(&mut seen), 0, "nobody watched: nothing copied");
    let watch = ctx.watch_output();
    run(p, &Events(Vec::new()), 16);
    assert_eq!(ctx.output(&mut seen), 16);
    // Input 1.0 on both channels times the gain the editor set.
    assert_eq!(seen, [15.8489f32; 4], "the mean of the main bus's channels");
    drop(watch);
    run(p, &Events(Vec::new()), 16);
    assert_eq!(ctx.output(&mut seen), 16, "let go: copying stopped");

    // The input reaches it too, as it arrived, before the gain.
    assert_eq!(ctx.input(&mut seen), 0, "nobody watched the input");
    let watch = ctx.watch_input();
    run(p, &Events(Vec::new()), 16);
    assert_eq!(ctx.input(&mut seen), 16);
    assert_eq!(
        seen, [1.0f32; 4],
        "the input, not what the device made of it"
    );
    assert_eq!(
        ctx.output(&mut seen),
        16,
        "watching the input copies no output"
    );
    drop(watch);
    run(p, &Events(Vec::new()), 16);
    assert_eq!(ctx.input(&mut seen), 16, "let go: copying stopped");

    // A signal reaches the processor before the next block, once however often it was raised.
    ctx.signal(3);
    ctx.signal(0);
    ctx.signal(3);
    ctx.signal(40);
    run(p, &Events(Vec::new()), 16);
    run(p, &Events(Vec::new()), 16);
    let signals = SIGNALS.with_borrow(|s| s.clone());
    println!("signals delivered {signals:?}");
    assert_eq!(
        signals,
        [0, 3],
        "each once, lowest first, the one past 31 dropped"
    );
    unsafe { ((*p).destroy.unwrap())(p) };
    let id = param_id("gain");
    assert_eq!(
        events,
        [
            (CLAP_EVENT_PARAM_GESTURE_BEGIN as u16, id, 0.0),
            (CLAP_EVENT_PARAM_VALUE as u16, id, 15.8489f32 as f64),
            (CLAP_EVENT_PARAM_GESTURE_END as u16, id, 0.0),
        ]
    );
}

#[test]
fn a_device_without_an_editor_offers_no_gui() {
    let (p, _h) = create();
    unsafe {
        assert!(((*p).get_extension.unwrap())(p, CLAP_EXT_GUI.as_ptr().cast()).is_null());
        ((*p).destroy.unwrap())(p);
    }
}

#[test]
fn an_editor_resizes_with_the_window_it_is_given() {
    let (p, _h) = create_device(1, "testedit");
    unsafe {
        let get = |id: &[u8]| ((*p).get_extension.unwrap())(p, id.as_ptr().cast());
        let gui = &*(get(CLAP_EXT_GUI) as *const clap_plugin_gui_t);
        assert!(
            !(gui.can_resize.unwrap())(p),
            "no editor to resize before the gui is created"
        );
        let api: &[u8] = if cfg!(target_os = "macos") {
            CLAP_WINDOW_API_COCOA
        } else if cfg!(target_os = "windows") {
            CLAP_WINDOW_API_WIN32
        } else {
            CLAP_WINDOW_API_X11
        };
        assert!((gui.create.unwrap())(p, api.as_ptr().cast(), false));
        assert!(
            (gui.can_resize.unwrap())(p),
            "the host's window may resize the editor, as the C++ bundle's says it may"
        );
        ((*p).destroy.unwrap())(p);
    }
}

#[test]
fn an_int_or_a_choice_rounds_a_half_to_even() {
    let int = ParamSpec::int("n", "N", 0, 14, 7);
    let choice = ParamSpec::choice("c", "C", &["a", "b", "c", "d"], 0);
    let switch = ParamSpec::bool("s", "S", false);
    let got: Vec<f64> = [0.5, 1.5, 2.5, 10.5, 3.4999, 3.5001]
        .map(|v| int.sanitise(v))
        .to_vec();
    println!(
        "int {got:?}, choice 2.5 -> {}, bool 0.5 -> {}",
        choice.sanitise(2.5),
        switch.sanitise(0.5)
    );
    assert_eq!(got, [0.0, 2.0, 2.0, 10.0, 3.0, 4.0]);
    assert_eq!(choice.sanitise(2.5), 2.0);
    assert_eq!(switch.sanitise(0.5), 1.0, "on from 0.5");
}

#[test]
fn a_continuous_value_is_held_as_given_within_its_range_and_steps() {
    let freq = ParamSpec::float("freq", "Frequency", 0.5, 5000.0, 220.0).with_skew(0.25);
    let depth = ParamSpec::float("depth", "Depth", 0.0, 1.0, 1.0).with_step(0.001);
    let output = ParamSpec::float("output", "Output", -12.0, 12.0, 0.0).with_step(0.1);
    assert_eq!(freq.skew(), 0.25);
    assert_eq!(
        freq.sanitise(180.0),
        180.0,
        "the travel's skew moves nothing"
    );
    assert_eq!(freq.sanitise(-3.0), 0.5, "clamped");
    assert_eq!(freq.sanitise(9e9), 5000.0);
    assert_eq!(freq.sanitise(f64::NAN), 220.0);
    assert_eq!(depth.sanitise(0.45), f64::from(0.45f32));
    assert_eq!(output.sanitise(0.0), 0.0, "a step lands on zero exactly");
    assert_eq!(output.sanitise(0.26), f64::from(0.3f32));
    let bias = ParamSpec::float("bias", "Bias", -0.9, 0.9, 0.0).with_step(0.001);
    assert_eq!(bias.sanitise(0.0), 0.0, "also counted from an uneven end");
    assert_eq!(bias.sanitise(0.4), f64::from(0.4f32));
    for spec in [freq, depth, output, bias] {
        for i in 0..=1000 {
            let v = spec.sanitise(spec.from_norm(f64::from(i) / 1000.0));
            assert_eq!(spec.sanitise(v), v, "{}: {v} stays", spec.key);
        }
    }
}

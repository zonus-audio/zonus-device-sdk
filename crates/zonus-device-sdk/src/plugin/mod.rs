//! One device instance: the `clap_plugin` a host holds, and the extensions it asks for.
//!
//! Split along the CLAP extensions it implements:
//!     mod.rs      lifecycle and the extension table
//!     process.rs  `process`: audio, notes, parameter events, the transport
//!     ports.rs    `clap.audio-ports`, `clap.note-ports`
//!     params.rs   `clap.params`
//!     state.rs    `clap.state`, `clap.latency`, `clap.tail`
//!     zonus.rs    the Zonus extensions of `docs/clap-extensions.md`
//!     gui.rs      `clap.gui`

mod gui;
mod params;
mod ports;
mod process;
mod state;
mod zonus;

use gui::{GUI, Gui};
use params::PARAMS;
use ports::{AUDIO_PORTS, CONFIGURABLE_PORTS, NOTE_PORTS, copy_name};
use process::{apply_param_event, process};
use state::{LATENCY, STATE, TAIL, tail_samples};
use zonus::{BYPASS, DEVICE, GAIN_REDUCTION, MINI_VIEW, PARAM_KEYS, PRESETS, SIDECHAIN, THEME};

use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use zonus_clap_ext as ext;
use zonus_clap_sys::*;

use crate::device::{Block, MidiEvent, Processor, Transport};
use crate::editor::{EditorContext, EditorHandle, Parent, Shared};
use crate::param::ParamSpec;
use crate::registry::Entry;
use crate::state::State;

/// Room for the notes of a dense block, in and out, so adding one never allocates.
const MIDI_CAPACITY: usize = 8192;

/// What only the audio thread (and `activate`, which the host never overlaps with it) touches.
struct Audio {
    processor: Box<dyn Processor>,
    /// The main bus's channels, as wide as the bus is configured.
    scratch: Vec<Vec<f32>>,
    /// Every sidechain input's channels, input by input.
    side: Vec<Vec<f32>>,
    snapshot: Vec<f64>,
    /// The notes of the piece being run.
    midi: Vec<MidiEvent>,
    /// The notes the device played in the piece being run (`DeviceDef::midi_out`).
    midi_out: Vec<MidiEvent>,
    max_frames: u32,
    /// The host's tempo in BPM as of this block; 0 when the host gives none.
    tempo: f64,
    /// Where the block begins in the song, quarter notes (NaN without a beat timeline), and whether
    /// the transport runs.
    position: f64,
    playing: bool,
    /// The time signature, numerator and denominator, when the host tells.
    signature: Option<(i32, i32)>,
    sample_rate: f64,
}

#[repr(C)]
struct Plugin {
    /// First, so a `*const clap_plugin_t` is also a `*const Plugin`.
    clap: clap_plugin_t,
    entry: &'static Entry,
    host: *const clap_host_t,
    /// The plain values by parameter index, and what an editor did to them. The audio thread reads,
    /// the main thread (state, the host's flush, the editor) writes.
    shared: Arc<Shared>,
    /// The editor's lifecycle; main thread only.
    gui: Mutex<Gui>,
    /// The user presets as of the host's last `count`: the strings it was handed stay valid until the
    /// next one (`presets/1`).
    user_presets: Mutex<crate::presets::Bank>,
    /// (CLAP id, index), sorted by id.
    ids: Vec<(u32, usize)>,
    keys: Vec<CString>,
    persistent_id: CString,
    /// The input ports' names after the main one: the sidechains'.
    sidechain_names: Vec<CString>,
    /// The main bus's width (`clap.configurable-audio-ports`); changed only while deactivated.
    main_channels: AtomicU32,
    active: AtomicBool,
    /// The host bypasses the device (`bypass/1`); read at each `process` call's start.
    bypassed: AtomicBool,
    /// The latency the host was last told, and whether the processor's has moved from it since.
    latency: AtomicU32,
    latency_changed: AtomicBool,
    /// The tail in samples, as the values gave it at activation and after the last block.
    tail: AtomicU32,
    /// The mini view, main thread only, and the keys its last drag handed out (valid until the
    /// next drag, as `mini-view/1` says).
    mini_view: Mutex<Option<Box<dyn crate::MiniView>>>,
    mini_keys: Mutex<Vec<CString>>,
    /// The host's unrounded transport positions (`transport/1`), fetched once in `init`; null when
    /// the host does not offer them, and the CLAP transport is then all there is.
    exact_transport: AtomicPtr<ext::clap_zonus_transport_t>,
    audio: UnsafeCell<Audio>,
}

// The host calls the plugin from its main and audio threads as CLAP lays down; `audio` is reached
// from `activate`, `process` and `reset` only, which CLAP never overlaps.
unsafe impl Sync for Plugin {}
unsafe impl Send for Plugin {}

impl Plugin {
    fn params(&self) -> &'static [ParamSpec] {
        self.entry.def.params
    }

    fn index_of(&self, id: u32) -> Option<usize> {
        self.ids
            .binary_search_by_key(&id, |(i, _)| *i)
            .ok()
            .map(|i| self.ids[i].1)
    }

    fn value(&self, index: usize) -> f64 {
        self.shared.value(index)
    }

    fn set_value(&self, index: usize, v: f64) {
        self.shared.set_value(index, v);
    }

    fn main_channels(&self) -> usize {
        self.main_channels.load(Ordering::Relaxed) as usize
    }

    /// A host extension by its id, or null.
    fn host_extension<T>(&self, id: &[u8]) -> Option<&T> {
        let get = (unsafe { self.host.as_ref() })?.get_extension?;
        // SAFETY: the host answers with a table of the extension's type, or null.
        unsafe { (get(self.host, id.as_ptr().cast()) as *const T).as_ref() }
    }
}

/// The plugin behind `p`.
///
/// # Safety
/// `p` is a plugin made by [`create`], not yet destroyed.
unsafe fn from<'a>(p: *const clap_plugin_t) -> &'a Plugin {
    unsafe { &*((*p).plugin_data as *const Plugin) }
}

pub(crate) fn create(entry: &'static Entry, host: *const clap_host_t) -> *const clap_plugin_t {
    let def = entry.def;
    let mut ids: Vec<(u32, usize)> = def
        .params
        .iter()
        .enumerate()
        .map(|(i, p)| (crate::param::param_id(p.key), i))
        .collect();
    ids.sort_unstable();
    // Two keys with one id would make a parameter unreachable: refuse the device, as the C++ bundle does.
    if ids.windows(2).any(|w| w[0].0 == w[1].0) {
        return std::ptr::null();
    }
    let shared = Shared::new(
        def.params,
        def.id,
        def.presets,
        def.meter_slots,
        def.prepare,
    );
    let mut processor = (def.create)();
    processor.configure(def.main_bus.default_width as usize);
    let plugin = Box::new(Plugin {
        clap: clap_plugin_t {
            desc: &entry.descriptor,
            plugin_data: std::ptr::null_mut(),
            init: Some(init),
            destroy: Some(destroy),
            activate: Some(activate),
            deactivate: Some(deactivate),
            start_processing: Some(start_processing),
            stop_processing: Some(stop_processing),
            reset: Some(reset),
            process: Some(process),
            get_extension: Some(get_extension),
            on_main_thread: Some(on_main_thread),
        },
        entry,
        host,
        shared,
        gui: Mutex::new(Gui::default()),
        user_presets: Mutex::new(crate::presets::Bank::default()),
        ids,
        keys: def
            .params
            .iter()
            .map(|p| CString::new(p.key).expect("a key has no NUL"))
            .collect(),
        persistent_id: CString::new(def.id).expect("an id has no NUL"),
        sidechain_names: def
            .sidechains
            .iter()
            .map(|n| CString::new(*n).expect("a name has no NUL"))
            .collect(),
        main_channels: AtomicU32::new(def.main_bus.default_width),
        active: AtomicBool::new(false),
        bypassed: AtomicBool::new(false),
        latency: AtomicU32::new(0),
        latency_changed: AtomicBool::new(false),
        tail: AtomicU32::new(0),
        mini_view: Mutex::new(def.mini_view.map(|make| make())),
        mini_keys: Mutex::new(Vec::new()),
        exact_transport: AtomicPtr::new(std::ptr::null_mut()),
        audio: UnsafeCell::new(Audio {
            processor,
            scratch: Vec::new(),
            side: Vec::new(),
            snapshot: vec![0.0; def.params.len()],
            midi: Vec::new(),
            midi_out: Vec::new(),
            max_frames: 0,
            tempo: 0.0,
            position: f64::NAN,
            playing: false,
            signature: None,
            sample_rate: 44100.0,
        }),
    });
    let raw = Box::into_raw(plugin);
    // SAFETY: just made; the box lives until `destroy`.
    unsafe {
        (*raw).clap.plugin_data = raw.cast();
        &raw const (*raw).clap
    }
}

unsafe extern "C" fn init(p: *const clap_plugin_t) -> bool {
    let pl = unsafe { from(p) };
    pl.shared.connect(pl.host);
    // [main-thread], once: the struct it names is the host's for this instance's whole life, and
    // `process` reads it with no call (`docs/clap-extensions.md`, `transport/1`).
    if let Some(get) = pl
        .host_extension::<ext::clap_host_zonus_transport_t>(ext::CLAP_EXT_ZONUS_TRANSPORT)
        .and_then(|t| t.get)
    {
        let exact = unsafe { get(pl.host) };
        pl.exact_transport
            .store(exact.cast_mut(), Ordering::Release);
    }
    true
}

unsafe extern "C" fn destroy(p: *const clap_plugin_t) {
    // SAFETY: `plugin_data` is the box `create` leaked; the host calls this once.
    drop(unsafe { Box::from_raw((*p).plugin_data as *mut Plugin) });
}

unsafe extern "C" fn activate(
    p: *const clap_plugin_t,
    sample_rate: f64,
    _min: u32,
    max: u32,
) -> bool {
    let pl = unsafe { from(p) };
    // SAFETY: the host does not process while it activates.
    let a = unsafe { &mut *pl.audio.get() };
    a.max_frames = max;
    a.scratch = vec![vec![0.0; max as usize]; pl.main_channels()];
    a.side = vec![vec![0.0; max as usize]; pl.sidechain_names.len() * crate::SIDECHAIN_CHANNELS];
    a.midi = Vec::with_capacity(MIDI_CAPACITY);
    a.midi_out = Vec::with_capacity(if pl.entry.def.midi_out {
        MIDI_CAPACITY
    } else {
        0
    });
    a.sample_rate = if sample_rate > 0.0 {
        sample_rate
    } else {
        44100.0
    };
    a.processor.activate(sample_rate, max);
    // What was prepared at another rate, or never delivered, is stale: freed, and prepared anew
    // here, where the processor is the main thread's and takes it directly.
    pl.shared.handover.set_active(Some((sample_rate, max)));
    if let Some(prepared) = pl.shared.prepare(sample_rate, max) {
        drop(a.processor.receive(prepared));
    }
    a.processor.prime(&pl.shared.values());
    // CLAP allows the latency to change and be announced during activation.
    let latency = a.processor.latency();
    if pl.latency.swap(latency, Ordering::Relaxed) != latency
        && let Some(changed) = pl
            .host_extension::<clap_host_latency_t>(CLAP_EXT_LATENCY)
            .and_then(|extension| extension.changed)
    {
        unsafe { changed(pl.host) };
    }
    pl.latency_changed.store(false, Ordering::Relaxed);
    pl.tail.store(
        tail_samples(
            pl.entry.def,
            &*a.processor,
            &pl.shared.values(),
            a.sample_rate,
        ),
        Ordering::Relaxed,
    );
    pl.shared.output.set_rate(sample_rate);
    pl.active.store(true, Ordering::Release);
    true
}

unsafe extern "C" fn deactivate(p: *const clap_plugin_t) {
    let pl = unsafe { from(p) };
    pl.active.store(false, Ordering::Release);
    pl.shared.handover.set_active(None);
}

unsafe extern "C" fn start_processing(_: *const clap_plugin_t) -> bool {
    true
}

unsafe extern "C" fn stop_processing(_: *const clap_plugin_t) {}

unsafe extern "C" fn reset(p: *const clap_plugin_t) {
    // SAFETY: as in `activate`.
    unsafe { (*from(p).audio.get()).processor.reset() };
}

unsafe extern "C" fn on_main_thread(p: *const clap_plugin_t) {
    let pl = unsafe { from(p) };
    // What the processor gave back for a prepared object (`process` asked for this callback).
    pl.shared.handover.drain();
    if pl.latency_changed.swap(false, Ordering::AcqRel)
        && pl.active.load(Ordering::Acquire)
        && let Some(restart) = (unsafe { pl.host.as_ref() }).and_then(|h| h.request_restart)
    {
        unsafe { restart(pl.host) };
    }
}

// --- extensions --------------------------------------------------------------------------------

unsafe extern "C" fn get_extension(p: *const clap_plugin_t, id: *const c_char) -> *const c_void {
    if id.is_null() {
        return std::ptr::null();
    }
    let id = unsafe { CStr::from_ptr(id) };
    let is = |s: &'static [u8]| id == cstr(s);
    let def = unsafe { from(p) }.entry.def;
    if is(CLAP_EXT_AUDIO_PORTS) {
        return std::ptr::from_ref(&AUDIO_PORTS).cast();
    }
    if is(CLAP_EXT_CONFIGURABLE_AUDIO_PORTS) || is(CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT) {
        return std::ptr::from_ref(&CONFIGURABLE_PORTS).cast();
    }
    if is(CLAP_EXT_NOTE_PORTS) && (def.midi_in || def.midi_out) {
        return std::ptr::from_ref(&NOTE_PORTS).cast();
    }
    if is(CLAP_EXT_TAIL) {
        return std::ptr::from_ref(&TAIL).cast();
    }
    if is(CLAP_EXT_PARAMS) {
        return std::ptr::from_ref(&PARAMS).cast();
    }
    if is(CLAP_EXT_STATE) {
        return std::ptr::from_ref(&STATE).cast();
    }
    if is(CLAP_EXT_LATENCY) {
        return std::ptr::from_ref(&LATENCY).cast();
    }
    if is(CLAP_EXT_GUI) && unsafe { from(p) }.entry.def.editor.is_some() {
        return std::ptr::from_ref(&GUI).cast();
    }
    if id == ext::id::DEVICE {
        return std::ptr::from_ref(&DEVICE).cast();
    }
    if id == ext::id::PARAM_KEYS {
        return std::ptr::from_ref(&PARAM_KEYS).cast();
    }
    if id == ext::id::PRESETS {
        return std::ptr::from_ref(&PRESETS).cast();
    }
    if id == ext::id::GAIN_REDUCTION {
        return std::ptr::from_ref(&GAIN_REDUCTION).cast();
    }
    if id == ext::id::SIDECHAIN {
        return std::ptr::from_ref(&SIDECHAIN).cast();
    }
    if id == ext::id::MINI_VIEW {
        return std::ptr::from_ref(&MINI_VIEW).cast();
    }
    if id == ext::id::BYPASS {
        return std::ptr::from_ref(&BYPASS).cast();
    }
    if id == ext::id::THEME {
        return std::ptr::from_ref(&THEME).cast();
    }
    std::ptr::null()
}

//! One device instance, driven through the C ABI as a host drives it.

use std::ffi::{CStr, CString, c_char, c_void};

use zonus_clap_sys::*;

use crate::events::{EventList, MidiMsg, NoteEvent, OutEvent, OutputList, ParamEvent};
use crate::host::{Host, HostCalls};

/// A parameter, as the device lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    pub id: u32,
    pub key: Option<String>,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub flags: u32,
}

/// A factory preset as a device lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetInfo {
    pub name: String,
    pub tags: Vec<String>,
    /// (parameter key, plain value), in the order the device lists them.
    pub values: Vec<(String, f64)>,
}

/// One device instance.
pub struct Instance {
    pub(crate) plugin: *const clap_plugin_t,
    pub(crate) host: Box<Host>,
    out: Box<OutputList>,
    pub(crate) active: bool,
    /// The tempo the transport reports, BPM; 0 for a host with none.
    tempo: f64,
    /// The song position the transport reports at the next block, quarter notes (NaN for none),
    /// whether it runs, and the rate it advances at.
    position: f64,
    playing: bool,
    /// The time signature the transport reports, when it reports one.
    signature: Option<(u16, u16)>,
    sample_rate: f64,
    /// Frames processed so far: the steady time of a host that gives `transport/1`.
    steady_time: i64,
}

impl Instance {
    pub(crate) fn new(plugin: *const clap_plugin_t, host: Box<Host>) -> Instance {
        Instance {
            plugin,
            host,
            out: OutputList::new(),
            active: false,
            tempo: 0.0,
            position: f64::NAN,
            playing: false,
            signature: None,
            sample_rate: 44100.0,
            steady_time: 0,
        }
    }

    pub(crate) fn ext<T>(&self, id: &[u8]) -> Option<&T> {
        // SAFETY: the plugin is valid until `drop`; an extension is a static table.
        unsafe {
            (((*self.plugin).get_extension.unwrap())(self.plugin, id.as_ptr().cast()) as *const T)
                .as_ref()
        }
    }

    /// Makes the host report `bpm` in its transport from the next block on (0 for none).
    pub fn set_tempo(&mut self, bpm: f64) {
        self.tempo = bpm;
    }

    /// Makes the host report a beat timeline from `position` quarter notes, running or stopped;
    /// while it runs, each block moves it on by its length at the tempo.
    pub fn set_transport(&mut self, position: f64, playing: bool) {
        self.position = position;
        self.playing = playing;
    }

    /// Makes the host report a time signature from the next block on (`None` for none).
    pub fn set_time_signature(&mut self, signature: Option<(u16, u16)>) {
        self.signature = signature;
    }

    /// Bypasses (or un-bypasses) the plugin through `bypass/1`: from the next block on its audio
    /// passes as it came and the processor's bypassed path runs in place of `process`. False when
    /// the plugin does not offer the extension - the frozen C++ bundle does not, CLAP having no
    /// bypass of its own.
    pub fn set_bypassed(&mut self, bypassed: bool) -> bool {
        let Some(b) = self.ext::<zonus_clap_ext::clap_plugin_zonus_bypass_t>(
            zonus_clap_ext::id::BYPASS.to_bytes_with_nul(),
        ) else {
            return false;
        };
        let Some(set) = b.set else {
            return false;
        };
        // SAFETY: the plugin is live; `set` is [thread-safe] and the table the plugin's own.
        unsafe { set(self.plugin, bypassed) };
        true
    }

    /// Activates at `sample_rate` with blocks of at most `max_frames`, and starts processing.
    pub fn activate(&mut self, sample_rate: f64, max_frames: u32) {
        // SAFETY: as above.
        assert!(unsafe {
            ((*self.plugin).activate.unwrap())(self.plugin, sample_rate, 1, max_frames)
        });
        assert!(unsafe { ((*self.plugin).start_processing.unwrap())(self.plugin) });
        self.active = true;
        self.sample_rate = sample_rate;
    }

    pub fn params(&self) -> Vec<ParamInfo> {
        let p: &clap_plugin_params_t = self.ext(CLAP_EXT_PARAMS).expect("params");
        let keys: Option<&zonus_clap_ext::clap_plugin_zonus_param_keys_t> =
            self.ext(zonus_clap_ext::id::PARAM_KEYS.to_bytes_with_nul());
        // SAFETY: as above.
        unsafe {
            (0..(p.count.unwrap())(self.plugin))
                .map(|i| {
                    let mut info: clap_param_info_t = std::mem::zeroed();
                    assert!((p.get_info.unwrap())(self.plugin, i, &mut info));
                    let key = keys.and_then(|k| {
                        let s = (k.key.unwrap())(self.plugin, info.id);
                        (!s.is_null()).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
                    });
                    ParamInfo {
                        id: info.id,
                        key,
                        name: CStr::from_ptr(info.name.as_ptr())
                            .to_string_lossy()
                            .into_owned(),
                        min: info.min_value,
                        max: info.max_value,
                        default: info.default_value,
                        flags: info.flags,
                    }
                })
                .collect()
        }
    }

    pub fn value(&self, id: u32) -> Option<f64> {
        let p: &clap_plugin_params_t = self.ext(CLAP_EXT_PARAMS)?;
        let mut v = 0.0;
        // SAFETY: as above.
        unsafe { (p.get_value.unwrap())(self.plugin, id, &mut v) }.then_some(v)
    }

    /// The factory presets, by the `presets/1` extension; empty when the device has none.
    pub fn factory_presets(&self) -> Vec<PresetInfo> {
        self.presets_of(0)
    }

    /// The user's presets, by the same extension.
    pub fn user_presets(&self) -> Vec<PresetInfo> {
        self.presets_of(1)
    }

    /// Saves every parameter as the user preset `name`.
    pub fn save_user_preset(&self, name: &str) -> bool {
        let Some(p): Option<&zonus_clap_ext::clap_plugin_zonus_presets_t> =
            self.ext(zonus_clap_ext::id::PRESETS.to_bytes_with_nul())
        else {
            return false;
        };
        let name = CString::new(name).unwrap();
        // SAFETY: a live plugin and a NUL-terminated name.
        unsafe { (p.save_user.unwrap())(self.plugin, name.as_ptr()) }
    }

    pub fn delete_user_preset(&self, name: &str) -> bool {
        let Some(p): Option<&zonus_clap_ext::clap_plugin_zonus_presets_t> =
            self.ext(zonus_clap_ext::id::PRESETS.to_bytes_with_nul())
        else {
            return false;
        };
        let name = CString::new(name).unwrap();
        // SAFETY: as above.
        unsafe { (p.delete_user.unwrap())(self.plugin, name.as_ptr()) }
    }

    fn presets_of(&self, kind: u32) -> Vec<PresetInfo> {
        let Some(p): Option<&zonus_clap_ext::clap_plugin_zonus_presets_t> =
            self.ext(zonus_clap_ext::id::PRESETS.to_bytes_with_nul())
        else {
            return Vec::new();
        };
        let text = |s: *const c_char| unsafe { CStr::from_ptr(s).to_string_lossy().into_owned() };
        // SAFETY: strings are valid until the next `count` of the kind, which is not called in between.
        unsafe {
            (0..(p.count.unwrap())(self.plugin, kind))
                .map(|i| PresetInfo {
                    name: text((p.name.unwrap())(self.plugin, kind, i)),
                    tags: (0..(p.tag_count.unwrap())(self.plugin, kind, i))
                        .map(|t| text((p.tag.unwrap())(self.plugin, kind, i, t)))
                        .collect(),
                    values: (0..(p.value_count.unwrap())(self.plugin, kind, i))
                        .map(|e| {
                            let (mut key, mut value) = (std::ptr::null(), 0.0);
                            assert!((p.value.unwrap())(
                                self.plugin,
                                kind,
                                i,
                                e,
                                &mut key,
                                &mut value
                            ));
                            (text(key), value)
                        })
                        .collect(),
                })
                .collect()
        }
    }

    /// The device's persistent (registry) id.
    pub fn persistent_id(&self) -> Option<String> {
        let d: &zonus_clap_ext::clap_plugin_zonus_device_t =
            self.ext(zonus_clap_ext::id::DEVICE.to_bytes_with_nul())?;
        // SAFETY: a string valid for the plugin's life.
        unsafe {
            Some(
                CStr::from_ptr((d.persistent_id.unwrap())(self.plugin))
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }

    /// Sets parameters between blocks, as a host's flush does.
    pub fn set_values(&mut self, values: &[(u32, f64)]) {
        let events: Vec<ParamEvent> = values
            .iter()
            .map(|(id, value)| ParamEvent {
                time: 0,
                id: *id,
                value: *value,
            })
            .collect();
        let list = EventList::new(&events, &[], &[]);
        let p: &clap_plugin_params_t = self.ext(CLAP_EXT_PARAMS).expect("params");
        // SAFETY: the list is live for the call.
        unsafe { (p.flush.unwrap())(self.plugin, list.as_ptr(), std::ptr::null()) };
    }

    pub fn save_state(&self) -> Vec<u8> {
        let s: &clap_plugin_state_t = self.ext(CLAP_EXT_STATE).expect("state");
        let mut out: Vec<u8> = Vec::new();
        unsafe extern "C" fn write(
            st: *const clap_ostream_t,
            buf: *const c_void,
            size: u64,
        ) -> i64 {
            // SAFETY: ctx is the Vec above, buf holds `size` bytes.
            unsafe {
                (*((*st).ctx as *mut Vec<u8>))
                    .extend_from_slice(std::slice::from_raw_parts(buf.cast(), size as usize));
            }
            size as i64
        }
        let stream = clap_ostream_t {
            ctx: (&raw mut out).cast(),
            write: Some(write),
        };
        // SAFETY: as above.
        assert!(unsafe { (s.save.unwrap())(self.plugin, &stream) });
        out
    }

    pub fn load_state(&mut self, blob: &[u8]) -> bool {
        let s: &clap_plugin_state_t = self.ext(CLAP_EXT_STATE).expect("state");
        struct Source<'a>(&'a [u8]);
        unsafe extern "C" fn read(st: *const clap_istream_t, buf: *mut c_void, size: u64) -> i64 {
            // SAFETY: ctx is the Source below.
            unsafe {
                let src = &mut *((*st).ctx as *mut Source);
                let n = src.0.len().min(size as usize).min(1000);
                std::ptr::copy_nonoverlapping(src.0.as_ptr(), buf.cast(), n);
                src.0 = &src.0[n..];
                n as i64
            }
        }
        let mut source = Source(blob);
        let stream = clap_istream_t {
            ctx: (&raw mut source).cast(),
            read: Some(read),
        };
        // SAFETY: as above.
        unsafe { (s.load.unwrap())(self.plugin, &stream) }
    }

    /// One block: `input` (a channel per entry) through the device with `events`, the output back.
    pub fn process(&mut self, input: &[Vec<f32>], events: &[ParamEvent]) -> Vec<Vec<f32>> {
        self.process_notes(input, events, &[])
    }

    /// One block with parameter events and notes.
    pub fn process_notes(
        &mut self,
        input: &[Vec<f32>],
        events: &[ParamEvent],
        notes: &[NoteEvent],
    ) -> Vec<Vec<f32>> {
        self.process_events(input, events, notes, &[])
    }

    /// One block with parameter events, notes and raw MIDI.
    pub fn process_events(
        &mut self,
        input: &[Vec<f32>],
        events: &[ParamEvent],
        notes: &[NoteEvent],
        midi: &[MidiMsg],
    ) -> Vec<Vec<f32>> {
        self.run(&Input {
            main: input,
            sidechains: &[],
            params: events,
            notes,
            midi,
        })
        .main
    }

    /// One block of everything a host can hand in; the main output (as wide as the main input) and
    /// the notes the device sent.
    pub fn run(&mut self, input: &Input) -> Output {
        let frames = input.main[0].len();
        let mut ports: Vec<Vec<Vec<f32>>> = std::iter::once(input.main.to_vec())
            .chain(input.sidechains.iter().map(|s| s.to_vec()))
            .collect();
        let mut output = vec![vec![0.0f32; frames]; input.main.len()];
        let mut in_ptrs: Vec<Vec<*mut f32>> = ports
            .iter_mut()
            .map(|p| p.iter_mut().map(|c| c.as_mut_ptr()).collect())
            .collect();
        let mut out_ptrs: Vec<*mut f32> = output.iter_mut().map(|c| c.as_mut_ptr()).collect();
        let buffer = |ptrs: &mut Vec<*mut f32>| clap_audio_buffer_t {
            data32: ptrs.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: ptrs.len() as u32,
            latency: 0,
            constant_mask: 0,
        };
        let inputs: Vec<clap_audio_buffer_t> = in_ptrs.iter_mut().map(buffer).collect();
        let mut ob = buffer(&mut out_ptrs);
        let list = EventList::new(input.params, input.notes, input.midi);
        // SAFETY: the transport event is plain numbers; all zero is a stopped transport.
        let mut transport: clap_event_transport_t = unsafe { std::mem::zeroed() };
        transport.header.size = std::mem::size_of::<clap_event_transport_t>() as u32;
        transport.header.type_ = CLAP_EVENT_TRANSPORT as u16;
        transport.flags = CLAP_TRANSPORT_HAS_TEMPO;
        transport.tempo = self.tempo;
        if let Some((num, denom)) = self.signature {
            transport.flags |= CLAP_TRANSPORT_HAS_TIME_SIGNATURE;
            transport.tsig_num = num;
            transport.tsig_denom = denom;
        }
        if self.position.is_finite() {
            transport.flags |= CLAP_TRANSPORT_HAS_BEATS_TIMELINE;
            transport.song_pos_beats = (self.position * CLAP_BEATTIME_FACTOR as f64).round() as i64;
            if self.playing {
                transport.flags |= CLAP_TRANSPORT_IS_PLAYING;
            }
        }
        // A host with `transport/1` writes the unrounded position before the call and gives the
        // call a steady time to match; the default host has neither (-1: none, as CLAP allows).
        let steady_time = if self.host.offers_transport() {
            // SAFETY: the device reads the struct only inside `process`, which is not running.
            unsafe {
                *self.host.exact_transport.get() = zonus_clap_ext::clap_zonus_transport_t {
                    steady_time: self.steady_time,
                    song_pos_beats: self.position,
                    ..Default::default()
                };
            }
            self.steady_time
        } else {
            -1
        };
        self.steady_time += frames as i64;
        let pr = clap_process_t {
            steady_time,
            frames_count: frames as u32,
            transport: if self.tempo > 0.0 || self.position.is_finite() {
                &transport
            } else {
                std::ptr::null()
            },
            audio_inputs: inputs.as_ptr(),
            audio_outputs: &mut ob,
            audio_inputs_count: inputs.len() as u32,
            audio_outputs_count: 1,
            in_events: list.as_ptr(),
            out_events: self.out.as_ptr(),
        };
        // SAFETY: every pointer is live for the call.
        let status = unsafe { ((*self.plugin).process.unwrap())(self.plugin, &pr) };
        assert_ne!(
            status, CLAP_PROCESS_ERROR as clap_process_status,
            "process failed"
        );
        if self.playing && self.position.is_finite() {
            self.position += frames as f64 / self.sample_rate * self.tempo.max(0.0) / 60.0;
        }
        Output {
            main: output,
            notes: self.out.take(),
        }
    }

    /// Runs `on_main_thread` when the device asked for it since the last call, as a host's main
    /// loop would; whether it ran.
    pub fn idle(&mut self) -> bool {
        let asked = self.host.take_callback();
        if asked {
            // SAFETY: a live plugin, on the thread that made it (the test's main thread).
            unsafe { ((*self.plugin).on_main_thread.unwrap())(self.plugin) };
        }
        asked
    }

    /// Opens the device's editor embedded in `parent` (an `NSView*`, an `HWND`, an X11 window id),
    /// as a host does: `clap.gui`'s `create` with this platform's window API, then `set_parent`.
    /// Whether it opened. A test device whose editor only keeps the context it is given (to edit
    /// through, as an editor does) may be given any non-null value; a real editor needs a real view.
    pub fn open_editor(&mut self, parent: *mut c_void) -> bool {
        let Some(gui) = self.ext::<clap_plugin_gui_t>(CLAP_EXT_GUI) else {
            return false;
        };
        let api: &[u8] = if cfg!(target_os = "macos") {
            CLAP_WINDOW_API_COCOA
        } else if cfg!(target_os = "windows") {
            CLAP_WINDOW_API_WIN32
        } else {
            CLAP_WINDOW_API_X11
        };
        // SAFETY: a live plugin and its gui table; the window names the api `create` was given.
        unsafe {
            if !(gui.create.unwrap())(self.plugin, api.as_ptr().cast(), false) {
                return false;
            }
            let mut window: clap_window_t = std::mem::zeroed();
            window.api = api.as_ptr().cast();
            window.__bindgen_anon_1.ptr = parent;
            (gui.set_parent.unwrap())(self.plugin, &window)
        }
    }

    /// Closes the editor [`open_editor`](Self::open_editor) opened (`clap.gui`'s `destroy`).
    pub fn close_editor(&mut self) {
        if let Some(gui) = self.ext::<clap_plugin_gui_t>(CLAP_EXT_GUI) {
            // SAFETY: as above.
            unsafe { (gui.destroy.unwrap())(self.plugin) };
        }
    }

    /// What the device asked of the host so far.
    pub fn host_calls(&self) -> HostCalls {
        self.host.calls()
    }

    /// Stops and deactivates; `activate` starts it again (what a host does on `request_restart`).
    pub fn deactivate(&mut self) {
        if self.active {
            // SAFETY: as above.
            unsafe {
                ((*self.plugin).stop_processing.unwrap())(self.plugin);
                ((*self.plugin).deactivate.unwrap())(self.plugin);
            }
            self.active = false;
        }
    }

    /// The host's `reset`: the device forgets what it heard.
    pub fn reset(&mut self) {
        // SAFETY: as above.
        unsafe { ((*self.plugin).reset.unwrap())(self.plugin) };
    }
}

/// Everything one block hands a device.
#[derive(Clone, Copy, Default)]
pub struct Input<'a> {
    /// The main bus, a channel per entry; the block's length is its first channel's.
    pub main: &'a [Vec<f32>],
    /// Each sidechain input port (1, 2…), a channel per entry, as long as the main bus.
    pub sidechains: &'a [Vec<Vec<f32>>],
    pub params: &'a [ParamEvent],
    pub notes: &'a [NoteEvent],
    pub midi: &'a [MidiMsg],
}

/// What one block gave back.
#[derive(Clone, Debug, Default)]
pub struct Output {
    pub main: Vec<Vec<f32>>,
    pub notes: Vec<OutEvent>,
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.deactivate();
        // SAFETY: made by the factory, destroyed once.
        unsafe { ((*self.plugin).destroy.unwrap())(self.plugin) };
    }
}

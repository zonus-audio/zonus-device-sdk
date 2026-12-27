//! What an editor sees of its device, and what the plugin layer asks of an editor.
//!
//! An editor is another library's business (the toolkit, a window): this module knows only the
//! parameters it reads and edits ([`EditorContext`]) and the three things the host does to it
//! ([`EditorHandle`]). The device definition names a factory; the `gui` extension opens it in the
//! parent view the host gives.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use zonus_clap_sys::*;

use crate::param::ParamSpec;

/// A gesture's start, a new value, a gesture's end: what an edit tells the host.
const BEGIN: u32 = 1;
const VALUE: u32 = 2;
const END: u32 = 4;

/// The host's `clap.params` and the host itself, for `request_flush`: both thread-safe.
struct HostParams {
    host: *const clap_host_t,
    params: *const clap_host_params_t,
}

// SAFETY: `request_flush` is [thread-safe] by CLAP, and the host outlives the plugin.
unsafe impl Send for HostParams {}
unsafe impl Sync for HostParams {}

/// The host's `theme/1`, when it has one: [main-thread] calls only.
struct HostThemeExt {
    host: *const clap_host_t,
    ext: *const zonus_clap_ext::clap_host_zonus_theme_t,
}

// SAFETY: the host outlives the plugin; the calls are made on the main thread, where an editor
// and a mini view run.
unsafe impl Send for HostThemeExt {}
unsafe impl Sync for HostThemeExt {}

/// The plugin's parameter values, shared with its editor.
pub(crate) struct Shared {
    pub params: &'static [ParamSpec],
    /// The registry id and the embedded factory bank of the device this belongs to.
    pub device_id: &'static str,
    pub bank_json: Option<&'static str>,
    /// The plain values as `f64` bits.
    values: Box<[AtomicU64]>,
    /// What an editor did since the last block, by parameter: `BEGIN | VALUE | END`.
    edits: Box<[AtomicU32]>,
    host: OnceLock<HostParams>,
    /// The output, for an editor to draw.
    pub output: crate::monitor::Monitor,
    /// The main bus's input before the device processes it, for an editor to draw against the
    /// output.
    pub input: crate::monitor::Monitor,
    /// The gain reduction and the metering slots the audio thread publishes.
    pub reports: crate::reports::Reports,
    /// The state beyond the parameters: what the last load brought, and what an editor set since.
    /// Saved with the parameters.
    pub extra: Mutex<crate::Extra>,
    host_theme: OnceLock<HostThemeExt>,
    /// How often the host said its theme changed (`theme/1`'s `changed`).
    pub theme_changes: AtomicU64,
    /// A theme as if a host gave it, for a detached context under test.
    detached_theme: Mutex<Option<(u64, String)>>,
    /// The signals an editor raised since the last block, a bit each ([`EditorContext::signal`]).
    pub signals: AtomicU32,
    /// What `DeviceDef::prepare` made of the state, on its way to the processor and back.
    pub handover: crate::handover::Handover,
}

impl Shared {
    pub fn new(
        params: &'static [ParamSpec],
        device_id: &'static str,
        bank_json: Option<&'static str>,
        meter_slots: usize,
        prepare: Option<crate::handover::PrepareFn>,
    ) -> Arc<Shared> {
        Arc::new(Shared {
            params,
            device_id,
            bank_json,
            values: params
                .iter()
                .map(|p| AtomicU64::new(p.default.to_bits()))
                .collect(),
            edits: params.iter().map(|_| AtomicU32::new(0)).collect(),
            host: OnceLock::new(),
            output: crate::monitor::Monitor::new(),
            input: crate::monitor::Monitor::new(),
            reports: crate::reports::Reports::new(meter_slots),
            extra: Mutex::new(crate::Extra::new()),
            host_theme: OnceLock::new(),
            theme_changes: AtomicU64::new(0),
            detached_theme: Mutex::new(None),
            signals: AtomicU32::new(0),
            handover: crate::handover::Handover::new(prepare),
        })
    }

    /// The device's `prepare` with the state now (the parameters and what is beyond them) at
    /// `rate` and `max_frames`, on the calling thread (the main thread at `activate` or a state load;
    /// an editor's thread for [`EditorContext::set_extra`]).
    pub fn prepare(&self, rate: f64, max_frames: u32) -> Option<Box<dyn std::any::Any + Send>> {
        if !self.handover.prepares() {
            return None;
        }
        // A copy, taken under the lock and prepared from outside it: a prepare may be slow (an
        // impulse decoded and resampled) and may run beside another one, a save or an editor's
        // read, none of which it may hold up; and a prepare that panics leaves the state whole.
        let state = self.state();
        self.handover.run_prepare(&state, rate, max_frames)
    }

    fn state_with(&self, extra: crate::Extra) -> crate::State {
        crate::State {
            device: self.device_id.to_owned(),
            parameters: self
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| (p.key.to_owned(), self.value(i)))
                .collect(),
            extra,
        }
    }

    /// Everything the device saves, as it is now.
    pub fn state(&self) -> crate::State {
        let extra = self.extra.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.state_with(extra)
    }

    /// Takes a saved state of this device: every parameter it gives, the default of each it does
    /// not, and what is beyond them in place of what was there.
    pub fn restore(&self, state: crate::State) {
        *self.extra.lock().unwrap_or_else(|e| e.into_inner()) = state.extra;
        for (i, p) in self.params.iter().enumerate() {
            self.set_value(i, state.parameters.get(p.key).copied().unwrap_or(p.default));
        }
    }

    /// The state changed while the device is active: prepared now and put in the inbox for the
    /// next block. While inactive nothing is prepared: `activate` prepares at the rate it is given.
    /// The ticket is taken before the state is read, so a prepare that began before a newer one
    /// (from another thread, or before a re-activation) is refused rather than published after it.
    pub fn prepare_for_next_block(&self) {
        if let Some(ticket) = self.handover.begin()
            && let Some(prepared) = self.prepare(ticket.rate, ticket.max_frames)
        {
            self.handover.publish(ticket, prepared);
        }
    }

    /// The host's theme revision (with the changes it announced), or the detached one.
    fn theme_revision(&self) -> Option<u64> {
        if let Some(t) = self.host_theme.get() {
            // SAFETY: see `HostThemeExt`.
            let revision = unsafe { (*t.ext).revision.map(|f| f(t.host)) }?;
            return Some(revision.wrapping_add(self.theme_changes.load(Ordering::Acquire)));
        }
        let d = self
            .detached_theme
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        d.as_ref().map(|(r, _)| *r)
    }

    fn theme_json(&self) -> Option<String> {
        if let Some(t) = self.host_theme.get() {
            // SAFETY: see `HostThemeExt`; the string is valid until the next call.
            let ptr = unsafe { (*t.ext).get.map(|f| f(t.host)) }?;
            return (!ptr.is_null()).then(|| {
                unsafe { std::ffi::CStr::from_ptr(ptr) }
                    .to_string_lossy()
                    .into_owned()
            });
        }
        let d = self
            .detached_theme
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        d.as_ref().map(|(_, j)| j.clone())
    }

    /// Every value now, plain, in definition order.
    pub fn values(&self) -> Vec<f64> {
        (0..self.params.len()).map(|i| self.value(i)).collect()
    }

    /// Tells the host the state changed outside the parameters (`clap.state`'s `mark_dirty`).
    fn mark_dirty(&self) {
        let Some(h) = self.host.get() else { return };
        let Some(get) = (unsafe { h.host.as_ref() }).and_then(|x| x.get_extension) else {
            return;
        };
        // SAFETY: the host answers `get_extension` with a table or null; `mark_dirty` is [main-thread],
        // where an editor runs.
        let state =
            unsafe { get(h.host, CLAP_EXT_STATE.as_ptr().cast()) } as *const clap_host_state_t;
        if let Some(mark) = (unsafe { state.as_ref() }).and_then(|s| s.mark_dirty) {
            unsafe { mark(h.host) };
        }
    }

    /// Remembers where to ask the host for a flush; after the plugin's `init`.
    pub fn connect(&self, host: *const clap_host_t) {
        let Some(get) = (unsafe { host.as_ref() }).and_then(|h| h.get_extension) else {
            return;
        };
        // SAFETY: the host answers `get_extension` with a table or null.
        let params =
            unsafe { get(host, CLAP_EXT_PARAMS.as_ptr().cast()) } as *const clap_host_params_t;
        if !params.is_null() {
            self.host.set(HostParams { host, params }).ok();
        }
        // SAFETY: as above.
        let theme = unsafe { get(host, zonus_clap_ext::id::THEME.as_ptr()) }
            as *const zonus_clap_ext::clap_host_zonus_theme_t;
        if !theme.is_null() {
            self.host_theme.set(HostThemeExt { host, ext: theme }).ok();
        }
    }

    pub fn value(&self, index: usize) -> f64 {
        f64::from_bits(self.values[index].load(Ordering::Relaxed))
    }

    /// A value from the host, a preset, a saved state or an editor: stored, not echoed back.
    pub fn set_value(&self, index: usize, v: f64) {
        let v = self.params[index].sanitise(v);
        self.values[index].store(v.to_bits(), Ordering::Relaxed);
    }

    fn mark(&self, index: usize, bits: u32) {
        self.edits[index].fetch_or(bits, Ordering::AcqRel);
        if let Some(h) = self.host.get() {
            // SAFETY: see `HostParams`.
            if let Some(flush) = unsafe { (*h.params).request_flush } {
                unsafe { flush(h.host) };
            }
        }
    }

    /// Tells the host what an editor changed since the last call, as output events at time 0.
    ///
    /// # Safety
    /// `out` is the host's live output list, or null.
    pub unsafe fn emit_edits(&self, out: *const clap_output_events_t) {
        let Some(push) = (unsafe { out.as_ref() }).and_then(|o| o.try_push) else {
            return;
        };
        for (i, edit) in self.edits.iter().enumerate() {
            let bits = edit.swap(0, Ordering::AcqRel);
            if bits == 0 {
                continue;
            }
            let id = crate::param::param_id(self.params[i].key);
            let header = |size: usize, type_: u32| clap_event_header_t {
                size: size as u32,
                time: 0,
                space_id: CLAP_CORE_EVENT_SPACE_ID,
                type_: type_ as u16,
                flags: 0,
            };
            let gesture = |type_: u32| clap_event_param_gesture_t {
                header: header(size_of::<clap_event_param_gesture_t>(), type_),
                param_id: id,
            };
            if bits & BEGIN != 0 {
                let e = gesture(CLAP_EVENT_PARAM_GESTURE_BEGIN);
                unsafe { push(out, &e.header) };
            }
            if bits & VALUE != 0 {
                let e = clap_event_param_value_t {
                    header: header(
                        size_of::<clap_event_param_value_t>(),
                        CLAP_EVENT_PARAM_VALUE,
                    ),
                    param_id: id,
                    cookie: std::ptr::null_mut(),
                    note_id: -1,
                    port_index: -1,
                    channel: -1,
                    key: -1,
                    value: self.value(i),
                };
                unsafe { push(out, &e.header) };
            }
            if bits & END != 0 {
                let e = gesture(CLAP_EVENT_PARAM_GESTURE_END);
                unsafe { push(out, &e.header) };
            }
        }
    }
}

/// A device's parameters, as its editor reads and edits them. Cheap to clone; usable from any
/// thread (an edit reaches the host at its next block or flush).
#[derive(Clone)]
pub struct EditorContext {
    shared: Arc<Shared>,
}

impl EditorContext {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    /// A context on its own, with the parameters at their defaults and no host to tell: for
    /// previewing an editor and for testing one. Edits change its values and nothing else.
    pub fn detached(params: &'static [ParamSpec]) -> Self {
        Self {
            shared: Shared::new(params, "", None, 0, None),
        }
    }

    /// A context on its own for a whole device definition: its parameters, its id and its factory
    /// bank, so an editor under test has presets to browse.
    pub fn detached_for(def: &'static crate::DeviceDef) -> Self {
        Self {
            shared: Shared::new(
                def.params,
                def.id,
                def.presets,
                def.meter_slots,
                def.prepare,
            ),
        }
    }

    /// The device's registry id.
    pub fn device_id(&self) -> &'static str {
        self.shared.device_id
    }

    /// The factory presets, in the bank's order.
    pub fn factory_presets(&self) -> Vec<crate::presets::PresetInfo> {
        self.shared
            .bank_json
            .map(crate::presets::parse_bank)
            .unwrap_or_default()
    }

    /// The user's own presets of this device.
    pub fn user_presets(&self) -> Vec<crate::presets::PresetInfo> {
        crate::presets::user::list(self.shared.device_id)
    }

    /// Saves every parameter as a user preset called `name`; whether it was saved.
    pub fn save_user_preset(&self, name: &str, tags: &[String]) -> bool {
        let values: Vec<(&str, f64)> = self
            .shared
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| (p.key, self.shared.value(i)))
            .collect();
        crate::presets::user::save(self.shared.device_id, name, tags, &values)
    }

    /// Deletes the user preset `name`; whether there was one.
    pub fn delete_user_preset(&self, name: &str) -> bool {
        crate::presets::user::delete(self.shared.device_id, name)
    }

    /// Applies a preset: every parameter it lists takes its value and every one it does not list its
    /// default (a user preset is a full snapshot; a factory one is sparse and a whole sound over the
    /// defaults), each as one gesture so the host records and undoes it.
    pub fn apply_preset(&self, preset: &crate::presets::PresetInfo) {
        let listed: std::collections::HashMap<&str, f64> = preset
            .values
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect();
        for (i, p) in self.shared.params.iter().enumerate() {
            let value = listed.get(p.key).copied().unwrap_or(p.default);
            if (self.shared.value(i) - p.sanitise(value)).abs() > f64::EPSILON {
                self.begin(i);
                self.set(i, value);
                self.end(i);
            }
        }
    }

    /// The parameters, in the order of the definition; the index below is a place in this list.
    pub fn params(&self) -> &'static [ParamSpec] {
        self.shared.params
    }

    /// The index of the parameter with `key`.
    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.shared.params.iter().position(|p| p.key == key)
    }

    /// The plain value now, wherever it came from (the host's automation, a state, this editor).
    pub fn value(&self, index: usize) -> f64 {
        self.shared.value(index)
    }

    /// The user took hold of parameter `index`.
    pub fn begin(&self, index: usize) {
        self.shared.mark(index, BEGIN);
    }

    /// A new value for parameter `index`, rounded into its range as a host's would be.
    pub fn set(&self, index: usize, value: f64) {
        self.shared.set_value(index, value);
        self.shared.mark(index, VALUE);
    }

    /// The user let go of parameter `index`.
    pub fn end(&self, index: usize) {
        self.shared.mark(index, END);
    }

    /// The audio thread copies the device's output for [`output`](Self::output) while the returned
    /// guard lives (an editor holds it while it is open; nobody pays for it otherwise).
    pub fn watch_output(&self) -> crate::OutputWatch {
        crate::OutputWatch::new(self.shared.clone())
    }

    /// The device's newest output frames into `out` (the mean of the main bus's channels; at most
    /// [`crate::OUTPUT_FRAMES`], oldest first, zero where none came yet), and how many frames it
    /// has put out while watched, so a reader can tell whether anything new came.
    pub fn output(&self, out: &mut [f32]) -> u64 {
        self.shared.output.read(out)
    }

    /// The audio thread copies the main bus's input, as it arrives and before the device processes
    /// it, for [`input`](Self::input) while the returned guard lives: what an editor that draws input
    /// against output holds while it is open (the C++ devices' `SpectrumTap` on the input).
    pub fn watch_input(&self) -> crate::InputWatch {
        crate::InputWatch::new(self.shared.clone())
    }

    /// The newest input frames into `out`, as [`output`](Self::output) gives the output: the mean
    /// of the main bus's channels, at most [`crate::OUTPUT_FRAMES`], oldest first; the frames
    /// received while watched.
    pub fn input(&self, out: &mut [f32]) -> u64 {
        self.shared.input.read(out)
    }

    /// The rate the host runs the device at; None before it activated it (and for a detached
    /// context).
    pub fn sample_rate(&self) -> Option<f64> {
        self.shared.output.rate()
    }

    /// The gain reduction the device reports now, dB (0 for one that reports none).
    pub fn gain_reduction_db(&self) -> f32 {
        self.shared.reports.gain_reduction_db()
    }

    /// The value the audio thread last put in metering slot `slot` (`DeviceDef::meter_slots`).
    pub fn meter(&self, slot: usize) -> f32 {
        self.shared.reports.meter(slot)
    }

    /// What the device keeps in its state beyond the parameters under `name` (the IR player's
    /// impulse, a model's name), as the last load or edit left it.
    pub fn extra(&self, name: &str) -> Option<serde_json::Value> {
        let extra = self.shared.extra.lock().unwrap_or_else(|e| e.into_inner());
        extra.get(name).cloned()
    }

    /// Sets it. It is saved with the parameters, the host is told the state changed, and while the
    /// device is active its `DeviceDef::prepare` runs on the calling thread (the editor's: the main
    /// thread for an editor in a window, any other for one that calls from elsewhere) and what it
    /// makes reaches [`crate::Processor::receive`] at the next block. Not a parameter: the host
    /// neither automates nor undoes it.
    pub fn set_extra(&self, name: &str, value: impl Into<serde_json::Value>) {
        self.edit_extra([(name, Some(value.into()))]);
    }

    /// Sets several as one edit; `None` removes one.
    pub fn edit_extra<'a>(
        &self,
        edits: impl IntoIterator<Item = (&'a str, Option<serde_json::Value>)>,
    ) {
        let mut extra = self.shared.extra.lock().unwrap_or_else(|e| e.into_inner());
        for (name, value) in edits {
            match value {
                Some(value) => extra.insert(name.to_owned(), value),
                None => extra.remove(name),
            };
        }
        drop(extra);
        self.shared.mark_dirty();
        self.shared.prepare_for_next_block();
    }

    /// The host's theme's revision (`theme/1`): it moves whenever the theme does, so an editor
    /// polls this and re-reads [`host_theme`](Self::host_theme) only then. `None` when the host
    /// gives no theme (any host but Zonus): the editor wears its own choice. Main thread.
    pub fn host_theme_revision(&self) -> Option<u64> {
        self.shared.theme_revision()
    }

    /// The host's theme as a resolved theme file (the `zonus-theme` schema, what `zonus-ui`'s
    /// `ThemeSet::parse` reads); `None` without one. Main thread.
    pub fn host_theme(&self) -> Option<String> {
        self.shared.theme_json()
    }

    /// A theme as if a host gave it, for testing an editor with a detached context: each call is a
    /// new revision.
    #[doc(hidden)]
    pub fn feed_host_theme(&self, json: &str) {
        let mut d = self
            .shared
            .detached_theme
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let next = d.as_ref().map_or(1, |(r, _)| r + 1);
        *d = Some((next, json.to_owned()));
    }

    /// Raises signal `n` (0..32) for the processor: [`crate::Processor::signal`] is called with it
    /// at the start of the next block, once however often it was raised. What an editor asks of
    /// the audio thread that is not a parameter (the tone match's FORGET, the C++ device's
    /// `clearLearned`): neither saved, automated nor undone. Past 31 it is dropped.
    pub fn signal(&self, n: u32) {
        if n < 32 {
            self.shared.signals.fetch_or(1 << n, Ordering::AcqRel);
        }
    }

    /// The signals raised and not yet delivered, a bit each, taken: for testing an editor with a
    /// detached context, where no block delivers them.
    #[doc(hidden)]
    pub fn take_signals(&self) -> u32 {
        self.shared.signals.swap(0, Ordering::AcqRel)
    }

    /// Metering as if the device had published it, for testing an editor with a detached context.
    #[doc(hidden)]
    pub fn feed_meter(&self, slot: usize, value: f32) {
        self.shared.reports.set_meter(slot, value);
    }

    /// Input as if the host had sent it (`channels`' first `len` frames), for testing an editor that
    /// draws it with a detached context. Copied only while watched, as the real one is.
    #[doc(hidden)]
    pub fn feed_input(&self, channels: &[Vec<f32>], len: usize, rate: f64) {
        self.shared.output.set_rate(rate);
        self.shared.input.push(channels, len);
    }

    /// Output as if the device had played it (`channels`' first `len` frames), for testing an
    /// editor that draws it with a detached context. Copied only while watched, as the real one is.
    #[doc(hidden)]
    pub fn feed_output(&self, channels: &[Vec<f32>], len: usize, rate: f64) {
        self.shared.output.set_rate(rate);
        self.shared.output.push(channels, len);
    }
}

/// The host's parent view, as the platform names it.
#[derive(Clone, Copy, Debug)]
pub enum Parent {
    /// An `NSView*`.
    Cocoa(*mut c_void),
    /// An `HWND`.
    Win32(*mut c_void),
    /// An X11 window id.
    X11(u64),
}

/// An open editor. Dropping it closes it.
pub trait EditorHandle {
    fn resize(&mut self, width: u32, height: u32);
    fn show(&mut self);
    fn hide(&mut self);
}

/// How a device opens its editor; a `static` the definition points at.
pub trait EditorFactory: Sync {
    /// The size the editor wants, in logical pixels.
    fn size(&self) -> (u32, u32);

    /// Opens the editor in `parent`, `size` logical pixels.
    fn open(
        &self,
        context: EditorContext,
        parent: Parent,
        size: (u32, u32),
    ) -> Result<Box<dyn EditorHandle>, String>;
}

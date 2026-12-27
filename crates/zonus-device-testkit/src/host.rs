//! The host side the device sees: `clap_host_t` and the host extensions a device calls back into
//! (params, latency, state), each call counted so a test can say what the device asked for.

use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use zonus_clap_sys::*;

/// How often the device called back, by kind, since the instance was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostCalls {
    /// `request_callback`: the device wants `on_main_thread`.
    pub callbacks: u32,
    pub restarts: u32,
    /// `clap.latency`'s `changed`.
    pub latency_changed: u32,
    /// `clap.params`' `rescan`.
    pub rescans: u32,
    /// `clap.state`'s `mark_dirty`.
    pub dirty: u32,
}

#[derive(Default)]
struct Counters {
    callbacks: AtomicU32,
    /// Callbacks asked for and not yet run.
    pending: AtomicU32,
    restarts: AtomicU32,
    latency_changed: AtomicU32,
    rescans: AtomicU32,
    dirty: AtomicU32,
}

/// The host a device instance is given. `clap` first, so the pointer handed out is the host's.
#[repr(C)]
pub(crate) struct Host {
    pub clap: clap_host_t,
    counters: Counters,
    /// The theme `theme/1` gives (a file and its revision), when this host gives one, and the
    /// string handed out last.
    theme: Mutex<Option<(CString, u64)>>,
    /// Whether this host gives `transport/1`, and the struct it hands out: written by the instance
    /// before each `process` on the thread that then calls it, read by the device inside it.
    offers_transport: bool,
    pub(crate) exact_transport: UnsafeCell<zonus_clap_ext::clap_zonus_transport_t>,
}

impl Host {
    /// A host that gives `theme/1` with `json` as its theme, as Zonus does.
    pub fn with_theme(json: &str) -> Box<Host> {
        let host = Self::new();
        *host.theme.lock().unwrap() = Some((CString::new(json).unwrap_or_default(), 1));
        host
    }

    /// A new theme: the revision moves. False for a host without `theme/1`.
    pub fn set_theme(&self, json: &str) -> bool {
        let mut t = self.theme.lock().unwrap();
        match t.as_mut() {
            Some((j, r)) => {
                *j = CString::new(json).unwrap_or_default();
                *r += 1;
                true
            }
            None => false,
        }
    }

    /// A host that gives `transport/1`, as Zonus does.
    pub fn with_exact_transport() -> Box<Host> {
        let mut host = Self::new();
        host.offers_transport = true;
        host
    }

    pub fn offers_transport(&self) -> bool {
        self.offers_transport
    }

    pub fn new() -> Box<Host> {
        let mut host = Box::new(Host {
            clap: clap_host_t {
                clap_version: CLAP_VERSION,
                host_data: std::ptr::null_mut(),
                name: c"zonus-device-testkit".as_ptr(),
                vendor: c"".as_ptr(),
                url: c"".as_ptr(),
                version: c"0".as_ptr(),
                get_extension: Some(get_extension),
                request_restart: Some(request_restart),
                request_process: Some(request_nothing),
                request_callback: Some(request_callback),
            },
            counters: Counters::default(),
            theme: Mutex::new(None),
            offers_transport: false,
            // Never written yet: no call's steady time matches it (`transport/1`).
            exact_transport: UnsafeCell::new(zonus_clap_ext::clap_zonus_transport_t {
                steady_time: i64::MIN,
                ..Default::default()
            }),
        });
        host.clap.host_data = (&raw mut *host).cast();
        host
    }

    pub fn calls(&self) -> HostCalls {
        let c = &self.counters;
        let get = |a: &AtomicU32| a.load(Ordering::Relaxed);
        HostCalls {
            callbacks: get(&c.callbacks),
            restarts: get(&c.restarts),
            latency_changed: get(&c.latency_changed),
            rescans: get(&c.rescans),
            dirty: get(&c.dirty),
        }
    }

    /// Takes the pending `request_callback`s: whether there was one.
    pub fn take_callback(&self) -> bool {
        self.counters.pending.swap(0, Ordering::AcqRel) > 0
    }
}

fn counters<'a>(h: *const clap_host_t) -> &'a Counters {
    // SAFETY: `host_data` is the `Host` that owns `h`, alive while its instance is.
    unsafe { &(*((*h).host_data as *const Host)).counters }
}

unsafe extern "C" fn request_nothing(_: *const clap_host_t) {}

unsafe extern "C" fn request_restart(h: *const clap_host_t) {
    counters(h).restarts.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn request_callback(h: *const clap_host_t) {
    let c = counters(h);
    c.callbacks.fetch_add(1, Ordering::Relaxed);
    c.pending.fetch_add(1, Ordering::Release);
}

static PARAMS: clap_host_params_t = clap_host_params_t {
    rescan: Some(params_rescan),
    clear: Some(params_clear),
    request_flush: Some(request_nothing),
};

unsafe extern "C" fn params_rescan(h: *const clap_host_t, _: clap_param_rescan_flags) {
    counters(h).rescans.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "C" fn params_clear(_: *const clap_host_t, _: clap_id, _: clap_param_clear_flags) {}

static LATENCY: clap_host_latency_t = clap_host_latency_t {
    changed: Some(latency_changed),
};

unsafe extern "C" fn latency_changed(h: *const clap_host_t) {
    counters(h).latency_changed.fetch_add(1, Ordering::Relaxed);
}

static STATE: clap_host_state_t = clap_host_state_t {
    mark_dirty: Some(mark_dirty),
};

unsafe extern "C" fn mark_dirty(h: *const clap_host_t) {
    counters(h).dirty.fetch_add(1, Ordering::Relaxed);
}

fn host<'a>(h: *const clap_host_t) -> &'a Host {
    // SAFETY: as in `counters`.
    unsafe { &*((*h).host_data as *const Host) }
}

static TRANSPORT: zonus_clap_ext::clap_host_zonus_transport_t =
    zonus_clap_ext::clap_host_zonus_transport_t {
        get: Some(transport_get),
    };

unsafe extern "C" fn transport_get(
    h: *const clap_host_t,
) -> *const zonus_clap_ext::clap_zonus_transport_t {
    host(h).exact_transport.get()
}

static THEME: zonus_clap_ext::clap_host_zonus_theme_t = zonus_clap_ext::clap_host_zonus_theme_t {
    get: Some(theme_get),
    revision: Some(theme_revision),
};

unsafe extern "C" fn theme_get(h: *const clap_host_t) -> *const c_char {
    let t = host(h).theme.lock().unwrap();
    // The string lives in the host until the next `set_theme`, as the spec allows.
    t.as_ref().map_or(std::ptr::null(), |(j, _)| j.as_ptr())
}

unsafe extern "C" fn theme_revision(h: *const clap_host_t) -> u64 {
    host(h)
        .theme
        .lock()
        .unwrap()
        .as_ref()
        .map_or(0, |(_, r)| *r)
}

unsafe extern "C" fn get_extension(h: *const clap_host_t, id: *const c_char) -> *const c_void {
    if id.is_null() {
        return std::ptr::null();
    }
    // SAFETY: a NUL-terminated id.
    let id = unsafe { CStr::from_ptr(id) };
    let is = |s: &'static [u8]| id == cstr(s);
    if is(CLAP_EXT_PARAMS) {
        std::ptr::from_ref(&PARAMS).cast()
    } else if is(CLAP_EXT_LATENCY) {
        std::ptr::from_ref(&LATENCY).cast()
    } else if is(CLAP_EXT_STATE) {
        std::ptr::from_ref(&STATE).cast()
    } else if id == zonus_clap_ext::id::TRANSPORT && host(h).offers_transport {
        std::ptr::from_ref(&TRANSPORT).cast()
    } else if id == zonus_clap_ext::id::THEME && host(h).theme.lock().unwrap().is_some() {
        std::ptr::from_ref(&THEME).cast()
    } else {
        std::ptr::null()
    }
}

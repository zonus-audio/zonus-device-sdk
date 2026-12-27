//! The library's plugin factory: one plugin per definition.

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::OnceLock;

use zonus_clap_sys::*;

use crate::device::DeviceDef;
use crate::plugin;

/// A plugin's CLAP id is this prefix and the device's registry id. Frozen as hard as the registry
/// id is: it is how a host recognises the plugin a session was saved with.
pub const PLUGIN_ID_PREFIX: &str = "eu.zonus.devices.";

/// The CLAP id of the device with registry id `device`.
pub fn plugin_id(device: &str) -> String {
    format!("{PLUGIN_ID_PREFIX}{device}")
}

/// A descriptor and the strings it points into, which live as long as the library.
pub(crate) struct Entry {
    pub def: &'static DeviceDef,
    id: CString,
    _name: CString,
    _description: CString,
    _features: Vec<CString>,
    _feature_ptrs: Vec<*const c_char>,
    pub descriptor: clap_plugin_descriptor_t,
    bank: OnceLock<crate::presets::Bank>,
}

// The pointers point into the entry's own heap strings, which nothing mutates.
unsafe impl Send for Entry {}
unsafe impl Sync for Entry {}

impl Entry {
    fn new(def: &'static DeviceDef) -> Entry {
        let id = CString::new(plugin_id(def.id)).expect("a registry id has no NUL");
        let name = CString::new(def.name).expect("a name has no NUL");
        let description =
            CString::new(format!("Zonus {} ({})", def.name, def.category)).expect("no NUL");
        let features: Vec<CString> = def
            .features
            .iter()
            .map(|f| CString::new(*f).expect("no NUL"))
            .collect();
        let mut feature_ptrs: Vec<*const c_char> = features.iter().map(|f| f.as_ptr()).collect();
        feature_ptrs.push(std::ptr::null());
        let descriptor = clap_plugin_descriptor_t {
            clap_version: CLAP_VERSION,
            id: id.as_ptr(),
            name: name.as_ptr(),
            vendor: c"Zonus".as_ptr(),
            url: c"".as_ptr(),
            manual_url: c"".as_ptr(),
            support_url: c"".as_ptr(),
            version: c"0.0.0".as_ptr(),
            description: description.as_ptr(),
            features: feature_ptrs.as_ptr(),
        };
        Entry {
            def,
            id,
            _name: name,
            _description: description,
            _features: features,
            _feature_ptrs: feature_ptrs,
            descriptor,
            bank: OnceLock::new(),
        }
    }

    /// The factory presets, parsed on first use.
    pub(crate) fn bank(&self) -> &crate::presets::Bank {
        self.bank.get_or_init(|| {
            self.def
                .presets
                .map(crate::presets::Bank::parse)
                .unwrap_or_default()
        })
    }
}

static REGISTRY: OnceLock<Vec<Entry>> = OnceLock::new();

/// Builds the factory's list from `defs`, once; later calls change nothing.
pub fn init(defs: &'static [&'static DeviceDef]) {
    REGISTRY.get_or_init(|| defs.iter().map(|d| Entry::new(d)).collect());
}

/// The same, with the tag vocabulary the devices' presets draw from (`tags.json`), listed through the
/// `tag-vocabulary/1` factory.
pub fn init_with_tags(defs: &'static [&'static DeviceDef], tags: &'static str) {
    crate::discovery::set_tags(tags);
    init(defs);
}

pub(crate) fn entries() -> &'static [Entry] {
    REGISTRY.get().map_or(&[], |v| v.as_slice())
}

static PLUGIN_FACTORY: clap_plugin_factory_t = clap_plugin_factory_t {
    get_plugin_count: Some(get_plugin_count),
    get_plugin_descriptor: Some(get_plugin_descriptor),
    create_plugin: Some(create_plugin),
};

unsafe extern "C" fn get_plugin_count(_: *const clap_plugin_factory_t) -> u32 {
    entries().len() as u32
}

unsafe extern "C" fn get_plugin_descriptor(
    _: *const clap_plugin_factory_t,
    index: u32,
) -> *const clap_plugin_descriptor_t {
    entries()
        .get(index as usize)
        .map_or(std::ptr::null(), |e| &e.descriptor)
}

unsafe extern "C" fn create_plugin(
    _: *const clap_plugin_factory_t,
    host: *const clap_host_t,
    plugin_id: *const c_char,
) -> *const clap_plugin_t {
    if host.is_null() || plugin_id.is_null() {
        return std::ptr::null();
    }
    // SAFETY: the host passes a live host and a NUL-terminated id.
    let (host_version, wanted) = unsafe { ((*host).clap_version, CStr::from_ptr(plugin_id)) };
    if !clap_version_is_compatible(host_version) {
        return std::ptr::null();
    }
    entries()
        .iter()
        .find(|e| e.id.as_c_str() == wanted)
        .map_or(std::ptr::null(), |e| plugin::create(e, host))
}

/// `clap_entry.get_factory`.
///
/// # Safety
/// `id` is NUL-terminated.
pub unsafe fn clap_factory(id: *const c_char) -> *const c_void {
    if id.is_null() {
        return std::ptr::null();
    }
    // SAFETY: by the contract above.
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_PLUGIN_FACTORY_ID_CSTR {
        return std::ptr::from_ref(&PLUGIN_FACTORY).cast();
    }
    if id == cstr(CLAP_PRESET_DISCOVERY_FACTORY_ID)
        || id == cstr(CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT)
    {
        return std::ptr::from_ref(&crate::discovery::PRESET_DISCOVERY_FACTORY).cast();
    }
    if id == zonus_clap_ext::id::TAG_VOCABULARY_FACTORY {
        return std::ptr::from_ref(&crate::discovery::TAG_VOCABULARY_FACTORY).cast();
    }
    std::ptr::null()
}

const CLAP_PLUGIN_FACTORY_ID_CSTR: &CStr = zonus_clap_sys::cstr(CLAP_PLUGIN_FACTORY_ID);

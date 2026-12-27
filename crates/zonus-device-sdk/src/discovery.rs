//! CLAP preset discovery and the Zonus tag vocabulary: every device's presets listed without making
//! the device, and the closed set of tags a browser groups its filters by. Both factories answer as
//! the C++ bundle's do (`ClapPresetDiscovery.cpp`, `ClapEntry.cpp`).
//!
//! One provider per device, each declaring two locations: the factory bank inside the plugin (a
//! preset's load key its name) and the user's folder of `.json` files, which `presets/1`'s
//! `save_user` writes into. A preset carries its plugin's CLAP id, its tags as features and the
//! device's registry id as the extra info `zonus.persistent-id`. Loading stays the host's job, so
//! there is no `preset-load`.

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::OnceLock;

use zonus_clap_ext as ext;
use zonus_clap_sys::*;

use crate::presets::Bank;
use crate::registry::{Entry, entries};

const PERSISTENT_ID_KEY: &CStr = c"zonus.persistent-id";

/// A provider's descriptor and the strings it points into, made once for the library's life.
struct ProviderEntry {
    entry: &'static Entry,
    id: CString,
    _name: CString,
    factory_location: CString,
    user_location: CString,
    plugin_id: CString,
    device_id: CString,
    descriptor: clap_preset_discovery_provider_descriptor_t,
}

// The pointers point into the entry's own heap strings, which nothing mutates.
unsafe impl Send for ProviderEntry {}
unsafe impl Sync for ProviderEntry {}

fn providers() -> &'static [ProviderEntry] {
    static P: OnceLock<Vec<ProviderEntry>> = OnceLock::new();
    P.get_or_init(|| {
        entries()
            .iter()
            .map(|e| {
                let name = e.def.name;
                let plugin_id = crate::plugin_id(e.def.id);
                let id = CString::new(format!("{plugin_id}.presets")).expect("no NUL");
                let n = CString::new(format!("{name} presets")).expect("no NUL");
                let descriptor = clap_preset_discovery_provider_descriptor_t {
                    clap_version: CLAP_VERSION,
                    id: id.as_ptr(),
                    name: n.as_ptr(),
                    vendor: c"Zonus".as_ptr(),
                };
                ProviderEntry {
                    entry: e,
                    id,
                    _name: n,
                    factory_location: CString::new(format!("{name} factory presets"))
                        .expect("no NUL"),
                    user_location: CString::new(format!("{name} user presets")).expect("no NUL"),
                    plugin_id: CString::new(plugin_id).expect("no NUL"),
                    device_id: CString::new(e.def.id).expect("no NUL"),
                    descriptor,
                }
            })
            .collect()
    })
}

pub(crate) static PRESET_DISCOVERY_FACTORY: clap_preset_discovery_factory_t =
    clap_preset_discovery_factory_t {
        count: Some(provider_count),
        get_descriptor: Some(provider_descriptor),
        create: Some(provider_create),
    };

unsafe extern "C" fn provider_count(_: *const clap_preset_discovery_factory_t) -> u32 {
    providers().len() as u32
}

unsafe extern "C" fn provider_descriptor(
    _: *const clap_preset_discovery_factory_t,
    index: u32,
) -> *const clap_preset_discovery_provider_descriptor_t {
    providers()
        .get(index as usize)
        .map_or(std::ptr::null(), |p| &p.descriptor)
}

/// One provider, alive between `create` and `destroy`.
#[repr(C)]
struct Provider {
    clap: clap_preset_discovery_provider_t,
    entry: &'static ProviderEntry,
    indexer: *const clap_preset_discovery_indexer_t,
    user_folder: CString,
}

unsafe fn provider<'a>(p: *const clap_preset_discovery_provider_t) -> &'a Provider {
    // SAFETY: `provider_data` is the box `provider_create` leaked, alive until `destroy`.
    unsafe { &*((*p).provider_data as *const Provider) }
}

unsafe extern "C" fn provider_create(
    _: *const clap_preset_discovery_factory_t,
    indexer: *const clap_preset_discovery_indexer_t,
    id: *const c_char,
) -> *const clap_preset_discovery_provider_t {
    if indexer.is_null() || id.is_null() {
        return std::ptr::null();
    }
    // SAFETY: a NUL-terminated id.
    let id = unsafe { CStr::from_ptr(id) };
    let Some(entry) = providers().iter().find(|p| p.id.as_c_str() == id) else {
        return std::ptr::null();
    };
    let folder = crate::presets::user::dir(entry.entry.def.id);
    let boxed = Box::new(Provider {
        clap: clap_preset_discovery_provider_t {
            desc: &entry.descriptor,
            provider_data: std::ptr::null_mut(),
            init: Some(provider_init),
            destroy: Some(provider_destroy),
            get_metadata: Some(provider_get_metadata),
            get_extension: Some(provider_get_extension),
        },
        entry,
        indexer,
        user_folder: CString::new(folder.to_string_lossy().as_bytes()).unwrap_or_default(),
    });
    let raw = Box::into_raw(boxed);
    // SAFETY: just made; the box lives until `destroy`.
    unsafe {
        (*raw).clap.provider_data = raw.cast();
        &raw const (*raw).clap
    }
}

unsafe extern "C" fn provider_init(p: *const clap_preset_discovery_provider_t) -> bool {
    let pr = unsafe { provider(p) };
    // SAFETY: the indexer outlives the provider.
    let Some(ix) = (unsafe { pr.indexer.as_ref() }) else {
        return false;
    };
    let json = clap_preset_discovery_filetype_t {
        name: c"Zonus preset".as_ptr(),
        description: c"A Zonus device preset, as JSON".as_ptr(),
        file_extension: c"json".as_ptr(),
    };
    let factory = clap_preset_discovery_location_t {
        flags: CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT,
        name: pr.entry.factory_location.as_ptr(),
        kind: CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN,
        location: std::ptr::null(),
    };
    // Declared whether or not it exists yet: the first save makes it, and a host watching the
    // location then finds the file without being told again.
    let user = clap_preset_discovery_location_t {
        flags: CLAP_PRESET_DISCOVERY_IS_USER_CONTENT,
        name: pr.entry.user_location.as_ptr(),
        kind: CLAP_PRESET_DISCOVERY_LOCATION_FILE,
        location: pr.user_folder.as_ptr(),
    };
    unsafe {
        if let Some(f) = ix.declare_filetype {
            f(pr.indexer, &json);
        }
        if let Some(f) = ix.declare_location {
            f(pr.indexer, &factory);
            f(pr.indexer, &user);
        }
    }
    true
}

unsafe extern "C" fn provider_destroy(p: *const clap_preset_discovery_provider_t) {
    // SAFETY: as in `provider`; the host calls this once.
    drop(unsafe { Box::from_raw((*p).provider_data as *mut Provider) });
}

unsafe extern "C" fn provider_get_extension(
    _: *const clap_preset_discovery_provider_t,
    _: *const c_char,
) -> *const c_void {
    std::ptr::null()
}

fn describe(
    pr: &Provider,
    bank: &Bank,
    flags: u32,
    r: &clap_preset_discovery_metadata_receiver_t,
    rp: *const clap_preset_discovery_metadata_receiver_t,
) {
    for p in &bank.presets {
        unsafe {
            if !r
                .begin_preset
                .is_some_and(|f| f(rp, p.name.as_ptr(), p.name.as_ptr()))
            {
                continue;
            }
            let id = clap_universal_plugin_id_t {
                abi: c"clap".as_ptr(),
                id: pr.entry.plugin_id.as_ptr(),
            };
            if let Some(f) = r.add_plugin_id {
                f(rp, &id);
            }
            if let Some(f) = r.set_flags {
                f(rp, flags);
            }
            if let Some(f) = r.add_feature {
                for t in &p.tags {
                    f(rp, t.as_ptr());
                }
            }
            if let Some(f) = r.add_extra_info {
                f(rp, PERSISTENT_ID_KEY.as_ptr(), pr.entry.device_id.as_ptr());
            }
        }
    }
}

unsafe extern "C" fn provider_get_metadata(
    p: *const clap_preset_discovery_provider_t,
    kind: u32,
    location: *const c_char,
    rp: *const clap_preset_discovery_metadata_receiver_t,
) -> bool {
    let pr = unsafe { provider(p) };
    let Some(r) = (unsafe { rp.as_ref() }) else {
        return false;
    };
    if kind == CLAP_PRESET_DISCOVERY_LOCATION_PLUGIN {
        describe(
            pr,
            pr.entry.entry.bank(),
            CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT,
            r,
            rp,
        );
        return true;
    }
    if kind != CLAP_PRESET_DISCOVERY_LOCATION_FILE || location.is_null() {
        return false;
    }
    // A file the host crawled to, or the folder itself when it asks for that.
    let target = std::path::PathBuf::from(
        unsafe { CStr::from_ptr(location) }
            .to_string_lossy()
            .as_ref(),
    );
    let files: Vec<std::path::PathBuf> = if target.is_dir() {
        let mut f: Vec<_> = std::fs::read_dir(&target)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        f.sort();
        f
    } else if target.is_file() {
        vec![target]
    } else {
        if let Some(f) = r.on_error {
            unsafe { f(rp, 0, c"no such preset file".as_ptr()) };
        }
        return false;
    };
    for f in files {
        if let Ok(json) = std::fs::read_to_string(&f) {
            describe(
                pr,
                &Bank::parse(&json),
                CLAP_PRESET_DISCOVERY_IS_USER_CONTENT,
                r,
                rp,
            );
        }
    }
    true
}

// --- tag-vocabulary/1 ------------------------------------------------------------------------

/// The vocabulary's groups: (id, name, tags as (id, name)).
struct Group {
    id: CString,
    name: CString,
    tags: Vec<(CString, CString)>,
}

static TAGS_JSON: OnceLock<&'static str> = OnceLock::new();

/// The vocabulary the library's devices draw their preset tags from (`resources/presets/tags.json`).
pub(crate) fn set_tags(json: &'static str) {
    TAGS_JSON.set(json).ok();
}

fn groups() -> &'static [Group] {
    static G: OnceLock<Vec<Group>> = OnceLock::new();
    G.get_or_init(|| {
        let Some(root) = TAGS_JSON
            .get()
            .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
        else {
            return Vec::new();
        };
        let text = |v: &serde_json::Value, k: &str| {
            CString::new(v[k].as_str().unwrap_or_default()).unwrap_or_default()
        };
        root["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|g| g.is_object())
            .map(|g| Group {
                id: text(g, "id"),
                name: text(g, "name"),
                tags: g["tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|t| (text(t, "id"), text(t, "name")))
                    .collect(),
            })
            .collect()
    })
}

pub(crate) static TAG_VOCABULARY_FACTORY: ext::clap_zonus_tag_vocabulary_factory_t =
    ext::clap_zonus_tag_vocabulary_factory_t {
        group_count: Some(group_count),
        group: Some(group),
        tag_count: Some(tag_count),
        tag: Some(tag),
    };

unsafe extern "C" fn group_count(_: *const ext::clap_zonus_tag_vocabulary_factory_t) -> u32 {
    groups().len() as u32
}

unsafe extern "C" fn group(
    _: *const ext::clap_zonus_tag_vocabulary_factory_t,
    index: u32,
    id: *mut *const c_char,
    name: *mut *const c_char,
) -> bool {
    match groups().get(index as usize) {
        Some(g) if !id.is_null() && !name.is_null() => {
            unsafe {
                *id = g.id.as_ptr();
                *name = g.name.as_ptr();
            }
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn tag_count(_: *const ext::clap_zonus_tag_vocabulary_factory_t, g: u32) -> u32 {
    groups().get(g as usize).map_or(0, |g| g.tags.len() as u32)
}

unsafe extern "C" fn tag(
    _: *const ext::clap_zonus_tag_vocabulary_factory_t,
    g: u32,
    index: u32,
    id: *mut *const c_char,
    name: *mut *const c_char,
) -> bool {
    match groups()
        .get(g as usize)
        .and_then(|g| g.tags.get(index as usize))
    {
        Some((i, n)) if !id.is_null() && !name.is_null() => {
            unsafe {
                *id = i.as_ptr();
                *name = n.as_ptr();
            }
            true
        }
        _ => false,
    }
}

//! A library's preset discovery and tag vocabulary, read as an indexing host reads them.

use std::ffi::{CStr, CString, c_char, c_void};

use zonus_clap_sys::*;

use crate::Library;

/// A preset as a provider describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiscoveredPreset {
    pub name: String,
    pub load_key: String,
    /// (abi, id) of each plugin it belongs to.
    pub plugins: Vec<(String, String)>,
    pub flags: u32,
    pub features: Vec<String>,
    pub extra: Vec<(String, String)>,
}

/// A location a provider declared.
#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub flags: u32,
    pub name: String,
    pub kind: u32,
    pub location: Option<String>,
}

/// What one provider declared and described.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub filetypes: Vec<String>,
    pub locations: Vec<Location>,
    /// The presets of every location, factory first.
    pub presets: Vec<DiscoveredPreset>,
}

/// (group id, group name, [(tag id, tag name)]).
pub type TagGroup = (String, String, Vec<(String, String)>);

fn text(s: *const c_char) -> String {
    if s.is_null() {
        String::new()
    } else {
        // SAFETY: a NUL-terminated string from the library, valid for the call.
        unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
    }
}

struct Indexer {
    clap: clap_preset_discovery_indexer_t,
    filetypes: Vec<String>,
    locations: Vec<Location>,
}

unsafe extern "C" fn declare_filetype(
    i: *const clap_preset_discovery_indexer_t,
    f: *const clap_preset_discovery_filetype_t,
) -> bool {
    // SAFETY: indexer_data is the Indexer; `f` is live for the call.
    let (ix, f) = unsafe { (&mut *((*i).indexer_data as *mut Indexer), &*f) };
    ix.filetypes.push(text(f.file_extension));
    true
}

unsafe extern "C" fn declare_location(
    i: *const clap_preset_discovery_indexer_t,
    l: *const clap_preset_discovery_location_t,
) -> bool {
    // SAFETY: as above.
    let (ix, l) = unsafe { (&mut *((*i).indexer_data as *mut Indexer), &*l) };
    ix.locations.push(Location {
        flags: l.flags,
        name: text(l.name),
        kind: l.kind,
        location: (!l.location.is_null()).then(|| text(l.location)),
    });
    true
}

unsafe extern "C" fn declare_soundpack(
    _: *const clap_preset_discovery_indexer_t,
    _: *const clap_preset_discovery_soundpack_t,
) -> bool {
    true
}

unsafe extern "C" fn no_extension(
    _: *const clap_preset_discovery_indexer_t,
    _: *const c_char,
) -> *const c_void {
    std::ptr::null()
}

fn receiver_of<'a>(
    r: *const clap_preset_discovery_metadata_receiver_t,
) -> &'a mut Vec<DiscoveredPreset> {
    // SAFETY: receiver_data is the Vec the receiver was made with.
    unsafe { &mut *((*r).receiver_data as *mut Vec<DiscoveredPreset>) }
}

fn current<'a>(
    r: *const clap_preset_discovery_metadata_receiver_t,
) -> Option<&'a mut DiscoveredPreset> {
    receiver_of(r).last_mut()
}

unsafe extern "C" fn on_error(
    _: *const clap_preset_discovery_metadata_receiver_t,
    _: i32,
    _: *const c_char,
) {
}

unsafe extern "C" fn begin_preset(
    r: *const clap_preset_discovery_metadata_receiver_t,
    name: *const c_char,
    key: *const c_char,
) -> bool {
    receiver_of(r).push(DiscoveredPreset {
        name: text(name),
        load_key: text(key),
        ..DiscoveredPreset::default()
    });
    true
}

unsafe extern "C" fn add_plugin_id(
    r: *const clap_preset_discovery_metadata_receiver_t,
    id: *const clap_universal_plugin_id_t,
) {
    // SAFETY: live for the call.
    let id = unsafe { &*id };
    if let Some(p) = current(r) {
        p.plugins.push((text(id.abi), text(id.id)));
    }
}

unsafe extern "C" fn set_soundpack_id(
    _: *const clap_preset_discovery_metadata_receiver_t,
    _: *const c_char,
) {
}

unsafe extern "C" fn set_flags(r: *const clap_preset_discovery_metadata_receiver_t, flags: u32) {
    if let Some(p) = current(r) {
        p.flags = flags;
    }
}

unsafe extern "C" fn ignore_text(
    _: *const clap_preset_discovery_metadata_receiver_t,
    _: *const c_char,
) {
}

unsafe extern "C" fn set_timestamps(
    _: *const clap_preset_discovery_metadata_receiver_t,
    _: clap_timestamp,
    _: clap_timestamp,
) {
}

unsafe extern "C" fn add_feature(
    r: *const clap_preset_discovery_metadata_receiver_t,
    f: *const c_char,
) {
    if let Some(p) = current(r) {
        p.features.push(text(f));
    }
}

unsafe extern "C" fn add_extra_info(
    r: *const clap_preset_discovery_metadata_receiver_t,
    k: *const c_char,
    v: *const c_char,
) {
    if let Some(p) = current(r) {
        p.extra.push((text(k), text(v)));
    }
}

impl Library {
    fn factory<T>(&self, id: &[u8]) -> Option<&T> {
        // SAFETY: the entry is valid while the library is loaded; a factory is a static table.
        unsafe { ((*self.entry).get_factory?(id.as_ptr().cast()) as *const T).as_ref() }
    }

    /// The preset-discovery provider with id `provider_id`: its locations, filled in, and every
    /// preset of them. `None` when the library has no such provider.
    pub fn discover(&self, provider_id: &str) -> Option<Provider> {
        let f: &clap_preset_discovery_factory_t = self.factory(CLAP_PRESET_DISCOVERY_FACTORY_ID)?;
        let fp: *const clap_preset_discovery_factory_t = f;
        let mut ix = Box::new(Indexer {
            clap: clap_preset_discovery_indexer_t {
                clap_version: CLAP_VERSION,
                name: c"zonus-device-testkit".as_ptr(),
                vendor: c"".as_ptr(),
                url: c"".as_ptr(),
                version: c"0".as_ptr(),
                indexer_data: std::ptr::null_mut(),
                declare_filetype: Some(declare_filetype),
                declare_location: Some(declare_location),
                declare_soundpack: Some(declare_soundpack),
                get_extension: Some(no_extension),
            },
            filetypes: Vec::new(),
            locations: Vec::new(),
        });
        ix.clap.indexer_data = (&raw mut *ix).cast();
        let id = CString::new(provider_id).ok()?;
        // SAFETY: the factory and the indexer are live for every call below.
        unsafe {
            let get = f.get_descriptor?;
            let desc = (0..f.count?(fp))
                .map(|i| &*get(fp, i))
                .find(|d| CStr::from_ptr(d.id) == id.as_c_str())?;
            let mut out = Provider {
                id: text(desc.id),
                name: text(desc.name),
                vendor: text(desc.vendor),
                ..Provider::default()
            };
            let p = f.create?(fp, &ix.clap, id.as_ptr());
            let p = p.as_ref()?;
            assert!(p.init?(p));
            let mut presets: Vec<DiscoveredPreset> = Vec::new();
            let receiver = clap_preset_discovery_metadata_receiver_t {
                receiver_data: (&raw mut presets).cast(),
                on_error: Some(on_error),
                begin_preset: Some(begin_preset),
                add_plugin_id: Some(add_plugin_id),
                set_soundpack_id: Some(set_soundpack_id),
                set_flags: Some(set_flags),
                add_creator: Some(ignore_text),
                set_description: Some(ignore_text),
                set_timestamps: Some(set_timestamps),
                add_feature: Some(add_feature),
                add_extra_info: Some(add_extra_info),
            };
            for l in &ix.locations {
                let loc = l
                    .location
                    .as_ref()
                    .map(|s| CString::new(s.as_str()).unwrap_or_default());
                p.get_metadata?(
                    p,
                    l.kind,
                    loc.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                    &receiver,
                );
            }
            p.destroy?(p);
            out.filetypes = std::mem::take(&mut ix.filetypes);
            out.locations = std::mem::take(&mut ix.locations);
            out.presets = presets;
            Some(out)
        }
    }

    /// The tag vocabulary (`tag-vocabulary/1`); empty without one.
    pub fn tag_vocabulary(&self) -> Vec<TagGroup> {
        let Some(f): Option<&zonus_clap_ext::clap_zonus_tag_vocabulary_factory_t> =
            self.factory(zonus_clap_ext::id::TAG_VOCABULARY_FACTORY.to_bytes_with_nul())
        else {
            return Vec::new();
        };
        let fp: *const zonus_clap_ext::clap_zonus_tag_vocabulary_factory_t = f;
        // SAFETY: strings valid for the library's life.
        unsafe {
            (0..(f.group_count.unwrap())(fp))
                .map(|g| {
                    let (mut id, mut name) = (std::ptr::null(), std::ptr::null());
                    assert!((f.group.unwrap())(fp, g, &mut id, &mut name));
                    let tags = (0..(f.tag_count.unwrap())(fp, g))
                        .map(|t| {
                            let (mut ti, mut tn) = (std::ptr::null(), std::ptr::null());
                            assert!((f.tag.unwrap())(fp, g, t, &mut ti, &mut tn));
                            (text(ti), text(tn))
                        })
                        .collect();
                    (text(id), text(name), tags)
                })
                .collect()
        }
    }
}

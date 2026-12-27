//! A host small enough to read: it loads a CLAP library (a file, or a macOS bundle), creates a
//! device from its plugin factory and drives it through the C ABI. The null tests run the same
//! input and automation through the C++ bundle and a Rust one with it and compare the output
//! ([`null`]).

mod discovery;
mod events;
mod host;
mod instance;
pub mod null;
mod query;

use std::ffi::{CStr, CString};
use std::path::Path;

use zonus_clap_sys::*;

pub use discovery::{DiscoveredPreset, Location, Provider, TagGroup};
pub use events::{MidiMsg, NoteEvent, OutEvent, ParamEvent};
pub use host::HostCalls;
pub use instance::{Input, Instance, Output, ParamInfo, PresetInfo};
pub use query::PortInfo;

/// A loaded CLAP library. Dropping it unloads the code, so keep it as long as its instances.
pub struct Library {
    entry: *const clap_plugin_entry_t,
    factory: *const clap_plugin_factory_t,
    path: CString,
    /// None for a library linked into this process (`from_entry`).
    lib: Option<libloading::Library>,
}

impl Library {
    /// Opens `path`: a library file, or a bundle directory (its `Contents/MacOS/<name>`).
    pub fn open(path: &Path) -> Result<Library, String> {
        let file = if path.is_dir() {
            let stem = path.file_stem().ok_or("a bundle with no name")?;
            path.join("Contents/MacOS").join(stem)
        } else {
            path.to_path_buf()
        };
        // SAFETY: loading code is the point; the caller names the library.
        let lib = unsafe { libloading::Library::new(&file) }
            .map_err(|e| format!("{}: {e}", file.display()))?;
        // SAFETY: `clap_entry` is a static of this type in every CLAP library.
        let entry: *const clap_plugin_entry_t = unsafe {
            let sym: libloading::Symbol<*const clap_plugin_entry_t> = lib
                .get(b"clap_entry\0")
                .map_err(|e| format!("no clap_entry: {e}"))?;
            *sym
        };
        let path_c = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: the entry is valid while the library is loaded.
        let factory = unsafe {
            let e = &*entry;
            if !(e.init.ok_or("no init")?)(path_c.as_ptr()) {
                return Err("clap_entry.init failed".into());
            }
            (e.get_factory.ok_or("no get_factory")?)(CLAP_PLUGIN_FACTORY_ID.as_ptr().cast())
        } as *const clap_plugin_factory_t;
        if factory.is_null() {
            return Err("no plugin factory".into());
        }
        Ok(Library {
            entry,
            factory,
            path: path_c,
            lib: Some(lib),
        })
    }

    /// The library whose `clap_entry` is `entry`, linked into this process: a crate's own tests
    /// drive its devices through the same door without building a file.
    pub fn from_entry(entry: &'static clap_plugin_entry_t) -> Result<Library, String> {
        let path = CString::default();
        // SAFETY: a CLAP entry, valid for the process's life.
        let factory = unsafe {
            if !(entry.init.ok_or("no init")?)(path.as_ptr()) {
                return Err("clap_entry.init failed".into());
            }
            (entry.get_factory.ok_or("no get_factory")?)(CLAP_PLUGIN_FACTORY_ID.as_ptr().cast())
        } as *const clap_plugin_factory_t;
        if factory.is_null() {
            return Err("no plugin factory".into());
        }
        Ok(Library {
            entry,
            factory,
            path,
            lib: None,
        })
    }

    /// Allocations, reallocations and frees made inside a device's `process` since the library
    /// loaded, when it was built with the allocation guard (`zonus_rt_guard_violations`, the SDK's
    /// `rt_guard`); `None` for a library without it (the C++ bundle, a release build).
    pub fn rt_violations(&self) -> Option<u64> {
        let lib = self.lib.as_ref()?;
        // SAFETY: the symbol, when present, is `extern "C" fn() -> u64` (export_rt_guard!).
        unsafe {
            let f: libloading::Symbol<unsafe extern "C" fn() -> u64> =
                lib.get(b"zonus_rt_guard_violations\0").ok()?;
            Some(f())
        }
    }

    /// The CLAP ids of the plugins, in the factory's order.
    pub fn plugin_ids(&self) -> Vec<String> {
        // SAFETY: the factory is valid while the library is loaded.
        unsafe {
            let f = &*self.factory;
            (0..(f.get_plugin_count.unwrap())(self.factory))
                .map(|i| {
                    let d = &*(f.get_plugin_descriptor.unwrap())(self.factory, i);
                    CStr::from_ptr(d.id).to_string_lossy().into_owned()
                })
                .collect()
        }
    }

    /// A new instance of the plugin with CLAP id `id`.
    pub fn create(&self, id: &str) -> Result<Instance, String> {
        self.create_on(id, host::Host::new())
    }

    /// The same, on a host that gives `theme/1` with `json`, as Zonus does.
    pub fn create_with_theme(&self, id: &str, json: &str) -> Result<Instance, String> {
        self.create_on(id, host::Host::with_theme(json))
    }

    /// The same, on a host that gives `transport/1`, as Zonus does: each block's position also
    /// reaches the device unrounded. The default host gives the CLAP transport alone (fixed-point
    /// beats), as another DAW does, and the null harness keeps to that.
    pub fn create_with_exact_transport(&self, id: &str) -> Result<Instance, String> {
        self.create_on(id, host::Host::with_exact_transport())
    }

    fn create_on(&self, id: &str, host: Box<host::Host>) -> Result<Instance, String> {
        let id_c = CString::new(id).map_err(|e| e.to_string())?;
        // SAFETY: as above.
        let plugin = unsafe {
            ((*self.factory).create_plugin.unwrap())(self.factory, &host.clap, id_c.as_ptr())
        };
        if plugin.is_null() {
            return Err(format!("no plugin {id}"));
        }
        // SAFETY: just made.
        if !unsafe { ((*plugin).init.unwrap())(plugin) } {
            return Err(format!("{id}: init failed"));
        }
        Ok(Instance::new(plugin, host))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the entry is valid until the library is dropped, after this.
        unsafe {
            if let Some(deinit) = (*self.entry).deinit {
                deinit();
            }
        }
        let _ = &self.path;
    }
}

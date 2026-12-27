//! The CLAP plugin layer the Zonus devices are written on.
//!
//! A device is a [`DeviceDef`] (its registry id, its parameters as the contract pins them) and a
//! [`Processor`] (its audio). [`export_devices!`] turns a list of definitions into a CLAP library
//! whose plugin factory lists them all, with plain-valued parameters whose ids come from their
//! stable keys, a versioned state in JSON ([`State`]), and the `device/1`,
//! `param-keys/1` and `presets/1` extensions of `docs/clap-extensions.md`.
//!
//! What a device exports is exactly what the C++ bundle (`ZonusDevices.clap`) exports, so the app
//! cannot tell which one it loaded.

mod denormals;
mod device;
mod discovery;
mod editor;
mod handover;
mod mini_view;
mod monitor;
mod param;
mod plugin;
pub mod presets;
mod registry;
mod reports;
pub mod rt_guard;
mod state;

pub use device::{
    Block, DeviceDef, MAX_MAIN_CHANNELS, MainBus, MidiEvent, Processor, SIDECHAIN_CHANNELS,
    Transport,
};
pub use editor::{EditorContext, EditorFactory, EditorHandle, Parent};
pub use mini_view::MiniView;
pub use monitor::{InputWatch, OUTPUT_FRAMES, OutputWatch};
pub use param::{ParamKind, ParamSpec, param_id};
pub use registry::{clap_factory, init, init_with_tags, plugin_id};
pub use serde_json as json;
pub use state::{Extra, STATE_VERSION, State, StateError};
pub use zonus_clap_sys as clap;

/// Exports `clap_entry` for the definitions in `$defs`, a `&'static [&'static DeviceDef]`, and with
/// `tags = $json` the tag vocabulary their presets draw from.
#[macro_export]
macro_rules! export_devices {
    ($defs:expr) => {
        $crate::export_devices!(@entry $crate::init($defs));
    };
    ($defs:expr, tags = $tags:expr) => {
        $crate::export_devices!(@entry $crate::init_with_tags($defs, $tags));
    };
    (@entry $init:expr) => {
        #[unsafe(no_mangle)]
        #[used]
        pub static clap_entry: $crate::clap::clap_plugin_entry_t =
            $crate::clap::clap_plugin_entry_t {
                clap_version: $crate::clap::CLAP_VERSION,
                init: Some({
                    unsafe extern "C" fn init(_path: *const ::core::ffi::c_char) -> bool {
                        $init;
                        true
                    }
                    init
                }),
                deinit: Some({
                    unsafe extern "C" fn deinit() {}
                    deinit
                }),
                get_factory: Some({
                    unsafe extern "C" fn get_factory(
                        id: *const ::core::ffi::c_char,
                    ) -> *const ::core::ffi::c_void {
                        $init;
                        unsafe { $crate::clap_factory(id) }
                    }
                    get_factory
                }),
            };
    };
}

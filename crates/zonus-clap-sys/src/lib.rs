//! Raw bindings to the CLAP 1.2.10 headers (free-audio/clap, MIT), vendored in `include/clap`.
//!
//! The bindings are generated once with bindgen 0.73 and committed (`src/bindings.rs`), so no
//! libclang is needed to build; `scripts/regenerate-bindings.sh` regenerates them. Every struct
//! carries bindgen's layout assertions (size, alignment, field offsets), checked at compile time
//! for the 64-bit targets the bindings were generated on.
//!
//! The header-defined constants bindgen cannot express (`CLAP_VERSION`, `CLAP_COLOR_TRANSPARENT`)
//! are written by hand below, and extension ids are also offered as `&CStr`.

#![no_std]
#![allow(non_camel_case_types, non_upper_case_globals, non_snake_case)]
#![allow(clippy::all)]

mod bindings;
pub use bindings::*;

/// `CLAP_VERSION_INIT`: the CLAP version these headers declare.
pub const CLAP_VERSION: clap_version_t = clap_version_t {
    major: CLAP_VERSION_MAJOR,
    minor: CLAP_VERSION_MINOR,
    revision: CLAP_VERSION_REVISION,
};

/// `CLAP_COLOR_TRANSPARENT`.
pub const CLAP_COLOR_TRANSPARENT: clap_color_t = clap_color_t {
    alpha: 0,
    red: 0,
    green: 0,
    blue: 0,
};

/// `CLAP_VERSION_IS_COMPATIBLE`: whether a plugin or host built against `v` can be used.
pub const fn clap_version_is_compatible(v: clap_version_t) -> bool {
    v.major >= 1
}

/// A NUL-terminated id from the headers (`b"clap.params\0"`) as a `&CStr`.
///
/// # Panics
/// At compile time, when used in a `const`, if `bytes` is not NUL-terminated or has an inner NUL.
pub const fn cstr(bytes: &'static [u8]) -> &'static core::ffi::CStr {
    match core::ffi::CStr::from_bytes_with_nul(bytes) {
        Ok(s) => s,
        Err(_) => panic!("not a NUL-terminated id"),
    }
}

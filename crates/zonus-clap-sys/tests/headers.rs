//! The bindings match the vendored headers: the version, and the ids and sizes the host relies on.
//! Struct layouts themselves are checked at compile time by bindgen's assertions in bindings.rs.

use zonus_clap_sys::*;

#[test]
fn version_is_1_2_10() {
    let v = CLAP_VERSION;
    println!("CLAP {}.{}.{}", v.major, v.minor, v.revision);
    assert_eq!((v.major, v.minor, v.revision), (1, 2, 10));
    assert!(clap_version_is_compatible(v));
    assert!(!clap_version_is_compatible(clap_version_t {
        major: 0,
        minor: 9,
        revision: 0
    }));
}

#[test]
fn ids_are_nul_terminated_strings() {
    for (id, want) in [
        (CLAP_EXT_PARAMS.as_slice(), "clap.params"),
        (CLAP_EXT_STATE.as_slice(), "clap.state"),
        (CLAP_EXT_AUDIO_PORTS.as_slice(), "clap.audio-ports"),
        (CLAP_EXT_GUI.as_slice(), "clap.gui"),
        (CLAP_PLUGIN_FACTORY_ID.as_slice(), "clap.plugin-factory"),
        (
            CLAP_PRESET_DISCOVERY_FACTORY_ID.as_slice(),
            "clap.preset-discovery-factory/2",
        ),
    ] {
        let got = cstr(id).to_str().unwrap();
        println!("{got}");
        assert_eq!(got, want);
    }
}

#[test]
fn string_sizes_and_event_layout_match_the_headers() {
    println!("CLAP_NAME_SIZE {CLAP_NAME_SIZE}, CLAP_PATH_SIZE {CLAP_PATH_SIZE}");
    assert_eq!(CLAP_NAME_SIZE, 256);
    assert_eq!(CLAP_PATH_SIZE, 1024);
    let sizes = [
        ("clap_event_header", size_of::<clap_event_header_t>(), 16),
        (
            "clap_event_param_value",
            size_of::<clap_event_param_value_t>(),
            56,
        ),
        ("clap_event_note", size_of::<clap_event_note_t>(), 40),
        ("clap_event_midi", size_of::<clap_event_midi_t>(), 24),
    ];
    for (name, got, want) in sizes {
        println!("{name}: {got} bytes (C: {want})");
        assert_eq!(got, want, "{name}");
    }
}

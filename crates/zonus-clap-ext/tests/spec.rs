//! The specification, the C header and the Rust types agree.

use zonus_clap_ext::*;

const SPEC: &str = include_str!("../../../docs/clap-extensions.md");
const HEADER: &str = include_str!("../include/zonus/clap-ext.h");

/// The C blocks of the specification, in order.
fn spec_c_blocks() -> Vec<&'static str> {
    SPEC.split("```c\n")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap())
        .collect()
}

#[test]
fn every_c_block_of_the_spec_is_in_the_header_verbatim() {
    let blocks = spec_c_blocks();
    println!("{} C blocks in the specification", blocks.len());
    assert_eq!(blocks.len(), 11, "one block per extension");
    let mut from = 0;
    for b in blocks {
        let at = HEADER[from..].find(b).map(|i| i + from);
        assert!(at.is_some(), "not in the header (or out of order):\n{b}");
        from = at.unwrap() + b.len();
    }
}

#[test]
fn the_spec_is_v1_and_has_no_open_questions() {
    assert!(SPEC.starts_with("# Zonus CLAP extensions — specification, version 1\n"));
    assert!(!SPEC.contains("Open questions"));
    assert!(!SPEC.contains("(draft)"));
}

#[test]
fn every_id_heading_of_the_spec_has_a_constant() {
    let headings: Vec<&str> = SPEC
        .lines()
        .filter_map(|l| l.strip_prefix("### `"))
        .filter_map(|l| l.strip_suffix('`'))
        .collect();
    let mut ids: Vec<&str> = id::PLUGIN_EXTENSIONS
        .iter()
        .map(|c| c.to_str().unwrap())
        .collect();
    ids.extend(
        [id::KEY_FORWARD, id::TRANSPORT, id::TAG_VOCABULARY_FACTORY].map(|c| c.to_str().unwrap()),
    );
    ids.sort();
    ids.dedup();
    let mut want = headings.clone();
    want.sort();
    println!("spec: {want:?}\nrust: {ids:?}");
    assert_eq!(ids, want);
    for h in headings {
        assert!(
            h.starts_with("eu.zonus.") && h.ends_with("/1"),
            "{h}"
        );
    }
}

#[test]
fn key_codes_are_above_unicode_and_distinct() {
    let named = [
        CLAP_ZONUS_KEY_SPACE,
        CLAP_ZONUS_KEY_REWIND,
        CLAP_ZONUS_KEY_F1,
        key_f(35).unwrap(),
        CLAP_ZONUS_KEY_NUMPAD_0,
        key_numpad_digit(9).unwrap(),
        CLAP_ZONUS_KEY_NUMPAD_ADD,
        CLAP_ZONUS_KEY_NUMPAD_DELETE,
    ];
    for k in named {
        println!("{k:#x}");
        assert!(k > char::MAX as u32 && !key_is_character(k));
    }
    assert_eq!(CLAP_ZONUS_KEY_NAMED, 0x110000);
    assert_eq!(CLAP_ZONUS_KEY_REWIND, 0x110000 + 19);
    assert!(key_f(35).unwrap() < CLAP_ZONUS_KEY_NUMPAD_0);
    assert_eq!(key_numpad_digit(9).unwrap() + 1, CLAP_ZONUS_KEY_NUMPAD_ADD);
    assert_eq!(
        (key_f(0), key_f(36), key_numpad_digit(10)),
        (None, None, None)
    );
    assert!(key_is_character('A' as u32) && key_is_character('+' as u32));
    assert!(!key_is_character(0xD800), "a surrogate is no scalar");
}

#[test]
fn modifier_bits_are_the_four_lowest() {
    let bits = [
        CLAP_ZONUS_KEY_MOD_SHIFT,
        CLAP_ZONUS_KEY_MOD_CTRL,
        CLAP_ZONUS_KEY_MOD_ALT,
        CLAP_ZONUS_KEY_MOD_META,
    ];
    println!("{bits:?}");
    assert_eq!(bits, [1, 2, 4, 8]);
    assert_eq!(KEY_MODIFIERS_ALL, 0xF);
}

#[test]
fn the_structs_are_function_tables_of_the_spec_size() {
    let p = size_of::<*const ()>();
    let sizes = [
        ("device", size_of::<clap_plugin_zonus_device_t>(), 1),
        ("param-keys", size_of::<clap_plugin_zonus_param_keys_t>(), 2),
        ("presets", size_of::<clap_plugin_zonus_presets_t>(), 9),
        (
            "gain-reduction",
            size_of::<clap_plugin_zonus_gain_reduction_t>(),
            2,
        ),
        ("sidechain", size_of::<clap_plugin_zonus_sidechain_t>(), 1),
        ("mini-view", size_of::<clap_plugin_zonus_mini_view_t>(), 5),
        ("bypass", size_of::<clap_plugin_zonus_bypass_t>(), 2),
        ("key-forward", size_of::<clap_host_zonus_key_forward_t>(), 1),
        ("host theme", size_of::<clap_host_zonus_theme_t>(), 2),
        ("plugin theme", size_of::<clap_plugin_zonus_theme_t>(), 1),
        (
            "host transport",
            size_of::<clap_host_zonus_transport_t>(),
            1,
        ),
        (
            "tag vocabulary",
            size_of::<clap_zonus_tag_vocabulary_factory_t>(),
            4,
        ),
    ];
    for (name, got, fns) in sizes {
        println!("{name}: {got} bytes, {fns} functions");
        assert_eq!(got, fns * p, "{name}");
    }
}

#[test]
fn the_transport_is_a_steady_time_and_five_doubles() {
    // The host writes it and the plugin reads it across the C ABI: its layout is the contract.
    let size = size_of::<clap_zonus_transport_t>();
    let offsets = [
        core::mem::offset_of!(clap_zonus_transport_t, steady_time),
        core::mem::offset_of!(clap_zonus_transport_t, song_pos_beats),
        core::mem::offset_of!(clap_zonus_transport_t, song_pos_seconds),
        core::mem::offset_of!(clap_zonus_transport_t, bar_start_beats),
        core::mem::offset_of!(clap_zonus_transport_t, loop_start_beats),
        core::mem::offset_of!(clap_zonus_transport_t, loop_end_beats),
    ];
    let align = align_of::<clap_zonus_transport_t>();
    println!("clap_zonus_transport: {size} bytes, alignment {align}, field offsets {offsets:?}");
    assert_eq!(size, 48);
    assert_eq!(align, 8);
    assert_eq!(offsets, [0, 8, 16, 24, 32, 40]);
    assert_eq!(id::TRANSPORT.to_bytes(), b"eu.zonus.transport/1");
}

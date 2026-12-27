/*
 * The Zonus CLAP extensions, version 1.
 *
 * The specification, with the reasons, is docs/clap-extensions.md in the zonus-device-sdk
 * repository. This header is its C form: every C block of the specification appears here
 * verbatim (a test of zonus-clap-ext checks it), and the Rust types of zonus-clap-ext are
 * generated from this header (scripts/regenerate-bindings.sh), so the three cannot drift.
 *
 * Needs the CLAP headers, any 1.2.x. Released extensions never change: a change is a new id with
 * the next version.
 *
 * SPDX-License-Identifier: MIT OR Apache-2.0
 */

#ifndef ZONUS_CLAP_EXT_H
#define ZONUS_CLAP_EXT_H

#include <clap/clap.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ---- eu.zonus.device/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_DEVICE[] = "eu.zonus.device/1";

typedef struct clap_plugin_zonus_device {
    // The registry id a project stores and a preset bank is filed under, e.g. "zonus.compressor".
    // Valid for the plugin's lifetime. [main-thread]
    const char *(CLAP_ABI *persistent_id)(const clap_plugin_t *plugin);
} clap_plugin_zonus_device_t;

/* ---- eu.zonus.param-keys/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_PARAM_KEYS[] = "eu.zonus.param-keys/1";

typedef struct clap_plugin_zonus_param_keys {
    // The stable key of a parameter, or NULL if the id is unknown. Valid for the plugin's lifetime.
    // [main-thread]
    const char *(CLAP_ABI *key)(const clap_plugin_t *plugin, clap_id param_id);
    // The id of the parameter with `key`; false if there is none. [main-thread]
    bool (CLAP_ABI *find)(const clap_plugin_t *plugin, const char *key, clap_id *out_id);
} clap_plugin_zonus_param_keys_t;

/* ---- eu.zonus.presets/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_PRESETS[] = "eu.zonus.presets/1";

// The kind argument below.
enum clap_zonus_preset_kind { CLAP_ZONUS_PRESET_FACTORY = 0, CLAP_ZONUS_PRESET_USER = 1 };

typedef struct clap_plugin_zonus_presets {
    // [main-thread]
    uint32_t (CLAP_ABI *count)(const clap_plugin_t *plugin, uint32_t kind);
    // Valid until the next count() of the same kind on this plugin.
    const char *(CLAP_ABI *name)(const clap_plugin_t *plugin, uint32_t kind, uint32_t index);
    // A sentence or two for the preset browser, or NULL when the preset has none (every preset of
    // the C++ banks today). Same validity as name().
    const char *(CLAP_ABI *description)(const clap_plugin_t *plugin, uint32_t kind, uint32_t index);
    uint32_t (CLAP_ABI *tag_count)(const clap_plugin_t *plugin, uint32_t kind, uint32_t index);
    // A tag id from the vocabulary. Same validity as name().
    const char *(CLAP_ABI *tag)(const clap_plugin_t *plugin, uint32_t kind, uint32_t index, uint32_t tag);
    uint32_t (CLAP_ABI *value_count)(const clap_plugin_t *plugin, uint32_t kind, uint32_t index);
    // false (and nothing written) when out of range. *out_key has the same validity as name().
    bool (CLAP_ABI *value)(const clap_plugin_t *plugin, uint32_t kind, uint32_t index, uint32_t entry,
                           const char **out_key, double *out_value);
    // Captures every parameter under `name`, replacing one of the same name. User kind only.
    bool (CLAP_ABI *save_user)(const clap_plugin_t *plugin, const char *name);
    bool (CLAP_ABI *delete_user)(const clap_plugin_t *plugin, const char *name);
} clap_plugin_zonus_presets_t;

/* ---- eu.zonus.gain-reduction/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_GAIN_REDUCTION[] = "eu.zonus.gain-reduction/1";

typedef struct clap_plugin_zonus_gain_reduction {
    // Whether this device reports gain reduction at all. [main-thread]
    bool (CLAP_ABI *has)(const clap_plugin_t *plugin);
    // Current gain reduction in dB, <= 0. Published atomically by the audio thread. [thread-safe]
    float (CLAP_ABI *get_db)(const clap_plugin_t *plugin);
} clap_plugin_zonus_gain_reduction_t;

/* ---- eu.zonus.sidechain/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_SIDECHAIN[] = "eu.zonus.sidechain/1";

typedef struct clap_plugin_zonus_sidechain {
    // Index into the plugin's input audio ports. [main-thread]
    bool (CLAP_ABI *in_use)(const clap_plugin_t *plugin, uint32_t input_port_index);
} clap_plugin_zonus_sidechain_t;

/* ---- eu.zonus.mini-view/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_MINI_VIEW[] = "eu.zonus.mini-view/1";

typedef struct clap_plugin_zonus_mini_view {
    // [main-thread] for all.
    bool (CLAP_ABI *has)(const clap_plugin_t *plugin);
    // Moves with the audio (redraw on the meter tick) rather than only with the parameters.
    bool (CLAP_ABI *is_live)(const clap_plugin_t *plugin);
    // Draws width x height into pixels (height * stride bytes) over background_argb (0xAARRGGBB).
    bool (CLAP_ABI *render)(const clap_plugin_t *plugin, uint8_t *pixels, uint32_t width, uint32_t height,
                            uint32_t stride, uint32_t background_argb);
    // The draggable handle at (x, y), or -1. Handle numbers mean nothing to the host.
    int32_t (CLAP_ABI *handle_at)(const clap_plugin_t *plugin, uint32_t width, uint32_t height, int32_t x, int32_t y);
    // What dragging `handle` to (x, y) sets: up to max (key, value) pairs written, count returned.
    // Keys are valid until the next drag_to on this plugin. Stateless: the host keeps the handle.
    uint32_t (CLAP_ABI *drag_to)(const clap_plugin_t *plugin, int32_t handle, uint32_t width, uint32_t height,
                                 int32_t x, int32_t y, const char **out_keys, double *out_values, uint32_t max);
} clap_plugin_zonus_mini_view_t;

/* ---- eu.zonus.bypass/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_BYPASS[] = "eu.zonus.bypass/1";

// CLAP has no bypass of its own (clap_process_t carries no flags): a host that bypasses a device
// says so here, and from the next process call
// on the plugin passes its audio through and runs the processor's bypassed path in its place, so
// whatever the device keeps running through a bypass (a sweep's LFO) keeps running. The bypass is
// not part of the device's state: the host keeps it.
typedef struct clap_plugin_zonus_bypass {
    // Bypasses (or un-bypasses) the plugin; from the next process call on. [thread-safe]
    void (CLAP_ABI *set)(const clap_plugin_t *plugin, bool bypassed);
    // Whether the plugin is bypassed now. [thread-safe]
    bool (CLAP_ABI *get)(const clap_plugin_t *plugin);
} clap_plugin_zonus_bypass_t;

/* ---- eu.zonus.key-forward/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_KEY_FORWARD[] = "eu.zonus.key-forward/1";

// Modifier bits. Any other bit is reserved: the plugin sends it as 0 and the host ignores it.
enum clap_zonus_key_modifier {
    CLAP_ZONUS_KEY_MOD_SHIFT = 1 << 0,
    CLAP_ZONUS_KEY_MOD_CTRL  = 1 << 1, // the Control key itself (on macOS ⌃, not ⌘)
    CLAP_ZONUS_KEY_MOD_ALT   = 1 << 2, // Alt; Option on macOS
    CLAP_ZONUS_KEY_MOD_META  = 1 << 3, // ⌘ on macOS; the Windows / Super key elsewhere, when known
};

// Key codes. A character key is its Unicode scalar, letters upper-case ('a' is sent as 'A').
// Every other key is named, above the Unicode range so the two can never collide.
enum clap_zonus_key {
    CLAP_ZONUS_KEY_NAMED = 0x110000,
    CLAP_ZONUS_KEY_SPACE = CLAP_ZONUS_KEY_NAMED + 1,
    CLAP_ZONUS_KEY_RETURN,
    CLAP_ZONUS_KEY_ESCAPE,
    CLAP_ZONUS_KEY_BACKSPACE,
    CLAP_ZONUS_KEY_TAB,
    CLAP_ZONUS_KEY_DELETE,
    CLAP_ZONUS_KEY_INSERT,
    CLAP_ZONUS_KEY_LEFT,
    CLAP_ZONUS_KEY_RIGHT,
    CLAP_ZONUS_KEY_UP,
    CLAP_ZONUS_KEY_DOWN,
    CLAP_ZONUS_KEY_PAGE_UP,
    CLAP_ZONUS_KEY_PAGE_DOWN,
    CLAP_ZONUS_KEY_HOME,
    CLAP_ZONUS_KEY_END,
    CLAP_ZONUS_KEY_PLAY,
    CLAP_ZONUS_KEY_STOP,
    CLAP_ZONUS_KEY_FAST_FORWARD,
    CLAP_ZONUS_KEY_REWIND,
    // F1..F35 are CLAP_ZONUS_KEY_F1 + 0..34.
    CLAP_ZONUS_KEY_F1 = CLAP_ZONUS_KEY_NAMED + 0x100,
    // The number pad: 0..9 are CLAP_ZONUS_KEY_NUMPAD_0 + 0..9.
    CLAP_ZONUS_KEY_NUMPAD_0 = CLAP_ZONUS_KEY_NAMED + 0x200,
    CLAP_ZONUS_KEY_NUMPAD_ADD = CLAP_ZONUS_KEY_NUMPAD_0 + 10,
    CLAP_ZONUS_KEY_NUMPAD_SUBTRACT,
    CLAP_ZONUS_KEY_NUMPAD_MULTIPLY,
    CLAP_ZONUS_KEY_NUMPAD_DIVIDE,
    CLAP_ZONUS_KEY_NUMPAD_DECIMAL,
    CLAP_ZONUS_KEY_NUMPAD_EQUALS,
    CLAP_ZONUS_KEY_NUMPAD_SEPARATOR,
    CLAP_ZONUS_KEY_NUMPAD_DELETE,
};

typedef struct clap_host_zonus_key_forward {
    // A key press the editor did not use. key is a key code above, modifiers the bits above, and
    // text the Unicode scalar the press produced (0 for none). Returns whether the host used it;
    // the plugin then stops, so a shortcut cannot also fall through to whatever is behind it.
    // [main-thread]
    bool (CLAP_ABI *forward)(const clap_host_t *host, uint32_t key, uint32_t modifiers, uint32_t text);
} clap_host_zonus_key_forward_t;

/* ---- eu.zonus.theme/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_THEME[] = "eu.zonus.theme/1";

typedef struct clap_host_zonus_theme {
    // The active theme as UTF-8 JSON in the zonus-theme schema (tokens, resolved: no base
    // references left). Valid until the next call or until changed() is delivered. [main-thread]
    const char *(CLAP_ABI *get)(const clap_host_t *host);
    // A number that changes whenever the theme does; lets the plugin skip re-reading. [main-thread]
    uint64_t (CLAP_ABI *revision)(const clap_host_t *host);
} clap_host_zonus_theme_t;

typedef struct clap_plugin_zonus_theme {
    // The host's theme changed; re-read it and repaint. [main-thread]
    void (CLAP_ABI *changed)(const clap_plugin_t *plugin);
} clap_plugin_zonus_theme_t;

/* ---- eu.zonus.transport/1 ---- */

static CLAP_CONSTEXPR const char CLAP_EXT_ZONUS_TRANSPORT[] = "eu.zonus.transport/1";

// The positions of a process call's transport (clap_process.transport) as the host computed them,
// in double precision: clap_event_transport_t rounds them to fixed point (clap_beattime and
// clap_sectime, 2^-31). A field holds only when that transport carries the flag named beside it.
typedef struct clap_zonus_transport {
    // clap_process.steady_time of the call it was written for; INT64_MIN until the host first
    // writes it. A host offering this extension gives every call a steady_time >= 0. The plugin
    // uses the struct only when the call's steady_time is >= 0 and equal to this one; otherwise
    // it reads the CLAP transport alone.
    int64_t steady_time;
    double song_pos_beats;   // quarter notes; CLAP_TRANSPORT_HAS_BEATS_TIMELINE
    double song_pos_seconds; // CLAP_TRANSPORT_HAS_SECONDS_TIMELINE
    double bar_start_beats;  // quarter notes; CLAP_TRANSPORT_HAS_BEATS_TIMELINE
    double loop_start_beats; // quarter notes; CLAP_TRANSPORT_IS_LOOP_ACTIVE
    double loop_end_beats;   // quarter notes; CLAP_TRANSPORT_IS_LOOP_ACTIVE
} clap_zonus_transport_t;

typedef struct clap_host_zonus_transport {
    // The host's struct for this plugin instance, never NULL, valid until the plugin is destroyed.
    // The plugin calls this once, from init(). [main-thread]
    // The struct it points to is shared memory: the host writes it on the audio thread right
    // before each process() call and at no other time, and the plugin reads it only inside
    // process(), so the two never overlap and neither side locks.
    const clap_zonus_transport_t *(CLAP_ABI *get)(const clap_host_t *host);
} clap_host_zonus_transport_t;

/* ---- eu.zonus.tag-vocabulary/1 ---- */

static CLAP_CONSTEXPR const char CLAP_ZONUS_TAG_VOCABULARY_FACTORY_ID[] = "eu.zonus.tag-vocabulary/1";

typedef struct clap_zonus_tag_vocabulary_factory {
    uint32_t (CLAP_ABI *group_count)(const struct clap_zonus_tag_vocabulary_factory *f);
    // Strings valid for the library's lifetime. false when out of range.
    bool (CLAP_ABI *group)(const struct clap_zonus_tag_vocabulary_factory *f, uint32_t group,
                           const char **out_id, const char **out_name);
    uint32_t (CLAP_ABI *tag_count)(const struct clap_zonus_tag_vocabulary_factory *f, uint32_t group);
    bool (CLAP_ABI *tag)(const struct clap_zonus_tag_vocabulary_factory *f, uint32_t group, uint32_t tag,
                         const char **out_id, const char **out_name);
} clap_zonus_tag_vocabulary_factory_t;

#ifdef __cplusplus
}
#endif

#endif // ZONUS_CLAP_EXT_H

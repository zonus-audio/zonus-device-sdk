# Zonus CLAP extensions — specification, version 1

**Status:** v1, settled 2026-10-21. Released extensions never
change (see Conventions). The C header is `crates/zonus-clap-ext/include/zonus/clap-ext.h`, and the
Rust types (`zonus-clap-ext`) are generated from it, so the two cannot drift. `zonus-plugin-host`
implements the host side, and the Zonus devices implement the plugin side.

These extensions replace the C ABI of the C++ app (`sdk/nativelib/ZonusDeviceAbi.h`, ABI version 12)
function for function. On the host side they surface as the `ZonusDevice` trait of
`zonus-plugin-api`.

## Conventions

- **Ids** are `eu.zonus.<name>/<version>`. An extension never changes once released; a
  change is a new id with the next version. A host asks for the highest version it knows and falls
  back.
- **A missing extension is a normal answer**, not an error. A third-party CLAP plugin has none of
  these, and every host code path must handle that.
- **Threading** follows CLAP: `[main-thread]` unless marked `[thread-safe]`.
- **Shared memory is the exception, and it is named.** Every extension is a function table, except
  `transport/1`. Its `get` hands the plugin a pointer to a struct the host writes **on the audio
  thread**. It is the first Zonus extension to share memory across the ABI. Its section states who
  writes the struct, when, and when the plugin may read it. Nothing else shares memory.
- **Strings** returned by the plugin are UTF-8, NUL-terminated, and owned by the plugin. Each
  function states how long a string stays valid. Strings passed in are owned by the caller and
  valid for the call.
- **Parameter values are plain**, in the parameter's own units, as CLAP's `params` extension uses
  them.
- **Stable keys:** projects, presets and automation refer to parameters by their **key**, the
  string id pinned in `devices/tests/DeviceContract.inc`, never by the numeric CLAP id. The
  `param-keys` extension maps between the two.

## Plugin extensions

### `eu.zonus.device/1`

```c
typedef struct clap_plugin_zonus_device {
    // The registry id a project stores and a preset bank is filed under, e.g. "zonus.compressor".
    // Valid for the plugin's lifetime. [main-thread]
    const char *(CLAP_ABI *persistent_id)(const clap_plugin_t *plugin);
} clap_plugin_zonus_device_t;
```

The presence of this extension is what marks a plugin as a Zonus device.

### `eu.zonus.param-keys/1`

```c
typedef struct clap_plugin_zonus_param_keys {
    // The stable key of a parameter, or NULL if the id is unknown. Valid for the plugin's lifetime.
    // [main-thread]
    const char *(CLAP_ABI *key)(const clap_plugin_t *plugin, clap_id param_id);
    // The id of the parameter with `key`; false if there is none. [main-thread]
    bool (CLAP_ABI *find)(const clap_plugin_t *plugin, const char *key, clap_id *out_id);
} clap_plugin_zonus_param_keys_t;
```

### `eu.zonus.presets/1`

A preset is a list of (key, value) pairs. Factory presets are **sparse**: they set what they care
about. User presets are **full** snapshots. Both carry tags from the closed vocabulary
(`tag-vocabulary` below).

```c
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
```

**Applying a preset is the host's job.** It reads the values and sets them as one undoable edit. The
plugin never applies a preset to itself, because undo, automation and the project file live on the
host's side.

**Listing across devices without creating them** (the old ABI's `zonusBank*` functions) uses CLAP's
standard **preset-discovery factory**: one provider per device, Zonus tags as preset features, and
the device's `persistent_id` as the location's plugin id. Nothing custom is needed there.

### `eu.zonus.gain-reduction/1`

```c
typedef struct clap_plugin_zonus_gain_reduction {
    // Whether this device reports gain reduction at all. [main-thread]
    bool (CLAP_ABI *has)(const clap_plugin_t *plugin);
    // Current gain reduction in dB, <= 0. Published atomically by the audio thread. [thread-safe]
    float (CLAP_ABI *get_db)(const clap_plugin_t *plugin);
} clap_plugin_zonus_gain_reduction_t;
```

### `eu.zonus.sidechain/1`

The sidechain inputs are ordinary CLAP audio ports, named through `audio-ports`. This extension adds
the one fact only the device knows: whether it is listening to a given input.

```c
typedef struct clap_plugin_zonus_sidechain {
    // Index into the plugin's input audio ports. [main-thread]
    bool (CLAP_ABI *in_use)(const clap_plugin_t *plugin, uint32_t input_port_index);
} clap_plugin_zonus_sidechain_t;
```

### `eu.zonus.mini-view/1`

The picture a mixer insert slot shows. It crosses as **pixels, not as a view**: dozens of slots
scrolling in a mixer must not be dozens of native views. Pixels are 4 bytes each, in the order
**B, G, R, A**, with straight (not premultiplied) alpha.

```c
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
```

As with presets, the device never writes the parameters. The host applies the values live while
dragging and commits one undoable edit on release.

### `eu.zonus.bypass/1`

CLAP has no bypass of its own: `clap_process_t` carries no flags, so a host cannot ask a plugin to
pass its audio through the ordinary way. A host that bypasses a device says so here.

```c
typedef struct clap_plugin_zonus_bypass {
    // Bypasses (or un-bypasses) the plugin; from the next process call on. [thread-safe]
    void (CLAP_ABI *set)(const clap_plugin_t *plugin, bool bypassed);
    // Whether the plugin is bypassed now. [thread-safe]
    bool (CLAP_ABI *get)(const clap_plugin_t *plugin);
} clap_plugin_zonus_bypass_t;
```

The flag is read once per `process` call, at its top: from that call on every piece runs the
processor's bypassed path (`Processor::process_bypassed`) and the
SDK passes the audio through without calling `process` - the hook is for what the device keeps
running through the bypass (a sweep's LFO). The pass-through is the SDK's,
not the device's. Bypass is not part of the device's state: it is not saved, it survives
deactivate/activate, and the host keeps it. A plugin that does not implement
the extension simply does not offer it, and a host asking finds no table.

## Host extension

### `eu.zonus.key-forward/1`

Keys a device's editor does not handle go back to the host, so the app's shortcuts keep working
while an editor has focus. The plugin asks the host for this extension.

```c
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
```

**Why our own codes.** CLAP has no keyboard convention (checked against CLAP 1.2.10), and the
systems' own key codes differ (a Windows virtual-key code with an "extended" bit, a macOS
function-key character), so they cannot be the contract. The modifier bits are the ones the app's shortcuts
already use (`zonus-app-core`'s `Mods`), read **physically**: CTRL is the
Control key on every platform and META is ⌘. The host maps them to its shortcut modifiers (on macOS
META is the command modifier, elsewhere CTRL is). The named key codes cover every key the app's
keymap can name (`zonus-app-core`'s `Key`).

### `eu.zonus.theme/1`

The device's editor follows the app's theme while it runs inside Zonus. The plugin asks the host for this extension. Without it, as in another host, the editor
uses its own saved choice, default Dark.

```c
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
```

The JSON carries the schema version of `zonus-theme`. A plugin that does not know a token keeps its
own default for it.

### `eu.zonus.transport/1`

Added 2026-11-24 (SDK `v0.23.0`, `zonus-plugin-host` `v0.14.0`). The song position a device is
given, exactly as the host computed it. CLAP's transport carries positions in fixed point
(`clap_beattime` and `clap_sectime`, 2^-31 of a beat or a second), and rounding into that format
moves a position by up to 2^-32 of a beat. A device that schedules on a beat grid then lands a
sample away from the host's own arithmetic. The C++ app's built-in devices read the engine's
`double` ppq (`src/engine/EnginePlayHead.h`). Its CLAP-hosted ports read it rounded, and an
arpeggiator step at 128 BPM fired one sample late: the block at sample 112128 decoded about
9e-12 of a beat low. The plugin asks the host for this extension.

```c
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
```

- **Data, not a call per block.** The plugin calls `get` once, from `init`, and keeps the pointer.
  The host fills one struct per instance before each `process()`. The writer and the reader are
  the same thread (the one holding CLAP's audio-thread role), in sequence, so nothing locks,
  allocates or calls back on the audio thread.
- **It completes the CLAP transport; it does not replace it.** The flags, the tempo (already a
  `double`), the time signature, the bar number and whether the transport plays or records come
  from `clap_process.transport` as before. A process call with no transport has no position, with
  or without this struct. Only the call's own transport is covered: a `CLAP_EVENT_TRANSPORT` inside
  its event list is read as CLAP gives it. The Zonus host sends none.
- **Stale is detected, not assumed.** A host offering the extension initialises the struct's
  `steady_time` to `INT64_MIN` and passes every `process()` call a `steady_time >= 0`. The plugin
  uses the struct only when the call's `steady_time` is `>= 0` and equal to the struct's. Anything
  else falls back to the CLAP transport for that call: a host that never wrote the struct or
  stopped writing it, or a call with no steady time (-1, which CLAP allows).
- **Every field is written; the SDK reads the beats.** The Zonus host fills all five positions, and
  its test checks each one. `zonus-device-sdk` reads only `song_pos_beats` today, because its
  `Transport` carries no bar start, seconds or loop. The others are there so that reading them later
  needs no `transport/2`.
- **Exact at the block start, and across a whole block.** A device that runs the block in one piece
  sees the host's `double` to the bit. The SDK splits a block at a parameter event or a transport
  event later than frame 0. The pieces after a split are told `position + frames / rate * tempo / 60`
  (the C++ bundle's `PlayHead::advance`). A device stepping per sample from that, such as the
  arpeggiator, can then differ in the last bits from the C++ app's built-in device. That device
  sees one block and computes `ppqAtBlockStart + i * beatsPerSample`
  (`devices/src/device/ArpDevice.cpp:749`). The C++ app does not split: it sets a device's
  automated parameter once, at the block's first sample (`src/engine/TrackAutomation.cpp:214-244`).
  The Rust engine also queues every parameter change at time 0 (`zonus-engine`
  `fx_graph.rs` `queue_param`, the host's `ParamTable::drain_pending`), and the Zonus host sends no
  transport events. So no block from the Zonus engine is split today, and the limit holds only for
  a split block, which only another host or a future sample-accurate automation would cause.
- **Without the extension** (any other host), a device reads the CLAP transport exactly as before:
  the fixed-point position, decoded as `song_pos_beats / CLAP_BEATTIME_FACTOR`.
- **The values are the host's own.** The Zonus host writes what its engine hands the processor
  (`zonus_plugin_api::Transport`), unrounded. For the beats that is
  `tempo_map.time_to_beat(block_start / sample_rate)`, the arithmetic of the C++ engine's
  `Transport::timingAt` (`src/engine/Transport.cpp:149`), which the C++ app's devices read.
- **Who reads it.** The Rust devices do, through the SDK: `Block::position_beats` and
  `Block::transport` are the exact position when the host offers it. The C++ device bundle is frozen
  and does not ask for it, so under the Zonus host it keeps the fixed-point position.

## Factory extension

### `eu.zonus.tag-vocabulary/1`

The closed preset-tag vocabulary is library-wide, not per device, so it is a **factory**, returned
by `clap_plugin_entry.get_factory`.

```c
typedef struct clap_zonus_tag_vocabulary_factory {
    uint32_t (CLAP_ABI *group_count)(const struct clap_zonus_tag_vocabulary_factory *f);
    // Strings valid for the library's lifetime. false when out of range.
    bool (CLAP_ABI *group)(const struct clap_zonus_tag_vocabulary_factory *f, uint32_t group,
                           const char **out_id, const char **out_name);
    uint32_t (CLAP_ABI *tag_count)(const struct clap_zonus_tag_vocabulary_factory *f, uint32_t group);
    bool (CLAP_ABI *tag)(const struct clap_zonus_tag_vocabulary_factory *f, uint32_t group, uint32_t tag,
                         const char **out_id, const char **out_name);
} clap_zonus_tag_vocabulary_factory_t;
```

## Mapping from the C++ ABI

| `ZonusDeviceAbi.h` (ABI 12) | here |
|---|---|
| `zonusDeviceAbi`, `zonusInitialise`, the `sizeof` handshake | gone: CLAP's own entry and versioning replace them |
| `zonusDeviceCount/Id/Name/Category` | the CLAP plugin factory (descriptors with features) |
| `zonusCreateDevice` / `zonusDestroyDevice` | `create_plugin` / `destroy` |
| `zonusDevicePersistentId` | `device/1` |
| `zonusDeviceHasGainReduction`, `…GainReductionDb` | `gain-reduction/1` |
| `zonusDeviceSidechainInputCount/Name` | CLAP `audio-ports` |
| `zonusDeviceSidechainInputInUse` | `sidechain/1` |
| `zonusDevicePreset*`, `zonusDeviceUserPreset*`, `…Save/DeleteUserPreset`, preset tags | `presets/1` |
| `zonusPresetTagGroup*`, `zonusPresetTag*` | `tag-vocabulary/1` factory |
| `zonusBank*` (presets without an instance) | CLAP preset-discovery factory |
| `zonusDeviceHasMiniView`, `…RenderMiniView`, `…MiniViewIsLive`, `…MiniViewHandleAt`, `…MiniViewDragTo` | `mini-view/1` |
| `zonusEditorOpen/Resize/Close` | CLAP `gui` (embedded, host-provided parent) |
| `zonusEditorSetKeyHandler` | host extension `key-forward/1` |
| — (new) | host extension `theme/1` with plugin `theme/1` for the change notification |
| the engine's play-head (a `double` ppq) | CLAP's transport, plus host extension `transport/1` for its positions unrounded |
| string parameter ids | `param-keys/1` |

## Decisions taken when v1 was settled (2026-10-21)

- **Preset descriptions:** `presets/1` carries `description()`, which may return NULL. The C++
  banks have none yet, but an extension never changes once released, and CLAP's preset-discovery
  metadata already has a description; one nullable function now spares a `presets/2` later.
- **`key-forward` modifiers and key codes:** our own bits and codes, defined above, because CLAP
  has no convention and the systems' codes differ. The draft's `int32_t key_code` became the
  defined `uint32_t key`.

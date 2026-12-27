//! The Zonus extensions: `device/1`, `param-keys/1`, `presets/1`, `gain-reduction/1`, `sidechain/1`,
//! `mini-view/1`, `bypass/1`, `theme/1` (the plugin's side).

use super::*;

pub(super) static DEVICE: ext::clap_plugin_zonus_device_t = ext::clap_plugin_zonus_device_t {
    persistent_id: Some(device_persistent_id),
};

unsafe extern "C" fn device_persistent_id(p: *const clap_plugin_t) -> *const c_char {
    unsafe { from(p) }.persistent_id.as_ptr()
}

pub(super) static PARAM_KEYS: ext::clap_plugin_zonus_param_keys_t =
    ext::clap_plugin_zonus_param_keys_t {
        key: Some(keys_key),
        find: Some(keys_find),
    };

unsafe extern "C" fn keys_key(p: *const clap_plugin_t, id: clap_id) -> *const c_char {
    let pl = unsafe { from(p) };
    pl.index_of(id)
        .map_or(std::ptr::null(), |i| pl.keys[i].as_ptr())
}

unsafe extern "C" fn keys_find(
    p: *const clap_plugin_t,
    key: *const c_char,
    out: *mut clap_id,
) -> bool {
    let pl = unsafe { from(p) };
    if key.is_null() || out.is_null() {
        return false;
    }
    let key = unsafe { CStr::from_ptr(key) };
    match pl.keys.iter().position(|k| k.as_c_str() == key) {
        Some(i) => {
            unsafe { *out = crate::param::param_id(pl.params()[i].key) };
            true
        }
        None => false,
    }
}

/// Presets: the factory bank (kind 0) and the user's own (kind 1, one file each in `presets::user`).
pub(super) static PRESETS: ext::clap_plugin_zonus_presets_t = ext::clap_plugin_zonus_presets_t {
    count: Some(presets_count),
    name: Some(presets_name),
    description: Some(presets_no_text),
    tag_count: Some(presets_tag_count),
    tag: Some(presets_tag),
    value_count: Some(presets_value_count),
    value: Some(presets_value),
    save_user: Some(presets_save_user),
    delete_user: Some(presets_delete_user),
};

const FACTORY: u32 = ext::CLAP_ZONUS_PRESET_FACTORY;
const USER: u32 = ext::CLAP_ZONUS_PRESET_USER;

/// The preset at `index` of `kind`, with the bank it sits in kept alive for the call by a lock.
fn with_preset<R>(
    p: *const clap_plugin_t,
    kind: u32,
    index: u32,
    f: impl FnOnce(&crate::presets::Preset) -> R,
) -> Option<R> {
    // SAFETY: a live plugin; its entry (and so its bank) lives as long as the library.
    let pl = unsafe { from(p) };
    match kind {
        FACTORY => pl.entry.bank().presets.get(index as usize).map(f),
        USER => pl
            .user_presets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .presets
            .get(index as usize)
            .map(f),
        _ => None,
    }
}

unsafe extern "C" fn presets_count(p: *const clap_plugin_t, kind: u32) -> u32 {
    let pl = unsafe { from(p) };
    match kind {
        FACTORY => pl.entry.bank().presets.len() as u32,
        USER => {
            // Read again from the folder at each count, as the C++ bundle does: the list the host
            // is about to walk, whose strings stay valid until the next count.
            let bank = crate::presets::user::list_bank(pl.entry.def.id);
            let n = bank.presets.len() as u32;
            *pl.user_presets.lock().unwrap_or_else(|e| e.into_inner()) = bank;
            n
        }
        _ => 0,
    }
}

// The strings below point into a preset that stays where it is until the next `count` of the kind
// (the factory bank for the library's life, the user list until the host counts again), which is the
// validity the extension promises, so the pointers are taken out from under the lock.
unsafe extern "C" fn presets_name(p: *const clap_plugin_t, kind: u32, index: u32) -> *const c_char {
    with_preset(p, kind, index, |x| x.name.as_ptr()).unwrap_or(std::ptr::null())
}

/// No preset has a description yet (the banks carry none); NULL is the spec's answer for that.
unsafe extern "C" fn presets_no_text(_: *const clap_plugin_t, _: u32, _: u32) -> *const c_char {
    std::ptr::null()
}

unsafe extern "C" fn presets_tag_count(p: *const clap_plugin_t, kind: u32, index: u32) -> u32 {
    with_preset(p, kind, index, |x| x.tags.len() as u32).unwrap_or(0)
}

unsafe extern "C" fn presets_tag(
    p: *const clap_plugin_t,
    kind: u32,
    index: u32,
    tag: u32,
) -> *const c_char {
    with_preset(p, kind, index, |x| {
        x.tags
            .get(tag as usize)
            .map_or(std::ptr::null(), |t| t.as_ptr())
    })
    .unwrap_or(std::ptr::null())
}

unsafe extern "C" fn presets_value_count(p: *const clap_plugin_t, kind: u32, index: u32) -> u32 {
    with_preset(p, kind, index, |x| x.values.len() as u32).unwrap_or(0)
}

unsafe extern "C" fn presets_value(
    p: *const clap_plugin_t,
    kind: u32,
    index: u32,
    entry: u32,
    key: *mut *const c_char,
    value: *mut f64,
) -> bool {
    if key.is_null() || value.is_null() {
        return false;
    }
    with_preset(p, kind, index, |x| {
        x.values.get(entry as usize).map(|(k, v)| (k.as_ptr(), *v))
    })
    .flatten()
    .is_some_and(|(k, v)| {
        unsafe {
            *key = k;
            *value = v;
        }
        true
    })
}

/// Every parameter, not a curated subset, under `name`.
unsafe extern "C" fn presets_save_user(p: *const clap_plugin_t, name: *const c_char) -> bool {
    if name.is_null() {
        return false;
    }
    let pl = unsafe { from(p) };
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    let values: Vec<(&str, f64)> = pl
        .params()
        .iter()
        .enumerate()
        .map(|(i, s)| (s.key, pl.value(i)))
        .collect();
    crate::presets::user::save(pl.entry.def.id, &name, &[], &values)
}

unsafe extern "C" fn presets_delete_user(p: *const clap_plugin_t, name: *const c_char) -> bool {
    if name.is_null() {
        return false;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    crate::presets::user::delete(unsafe { from(p) }.entry.def.id, &name)
}

pub(super) static GAIN_REDUCTION: ext::clap_plugin_zonus_gain_reduction_t =
    ext::clap_plugin_zonus_gain_reduction_t {
        has: Some(gain_reduction_has),
        get_db: Some(gain_reduction_db),
    };

unsafe extern "C" fn gain_reduction_has(p: *const clap_plugin_t) -> bool {
    unsafe { from(p) }.entry.def.gain_reduction
}

unsafe extern "C" fn gain_reduction_db(p: *const clap_plugin_t) -> f32 {
    let pl = unsafe { from(p) };
    if pl.entry.def.gain_reduction {
        pl.shared.reports.gain_reduction_db()
    } else {
        0.0
    }
}

pub(super) static BYPASS: ext::clap_plugin_zonus_bypass_t =
    ext::clap_plugin_zonus_bypass_t {
        set: Some(bypass_set),
        get: Some(bypass_get),
    };

unsafe extern "C" fn bypass_set(p: *const clap_plugin_t, bypassed: bool) {
    // The ordering as `active`'s: the host's thread stores, the audio thread loads at the call's
    // start. A single flag orders nothing else, but Release/Acquire keeps it from being torn.
    unsafe { from(p) }.bypassed.store(bypassed, Ordering::Release);
}

unsafe extern "C" fn bypass_get(p: *const clap_plugin_t) -> bool {
    unsafe { from(p) }.bypassed.load(Ordering::Acquire)
}

pub(super) static SIDECHAIN: ext::clap_plugin_zonus_sidechain_t =
    ext::clap_plugin_zonus_sidechain_t {
        in_use: Some(sidechain_in_use),
    };

/// Input port 0 is the main bus; port k is sidechain input k - 1.
unsafe extern "C" fn sidechain_in_use(p: *const clap_plugin_t, port: u32) -> bool {
    let pl = unsafe { from(p) };
    let def = pl.entry.def;
    match (port as usize).checked_sub(1) {
        Some(input) if input < def.sidechains.len() => def
            .sidechain_in_use
            .is_some_and(|f| f(&pl.shared.values(), input)),
        _ => false,
    }
}

pub(super) static MINI_VIEW: ext::clap_plugin_zonus_mini_view_t =
    ext::clap_plugin_zonus_mini_view_t {
        has: Some(mini_has),
        is_live: Some(mini_is_live),
        render: Some(mini_render),
        handle_at: Some(mini_handle_at),
        drag_to: Some(mini_drag_to),
    };

/// The instance's mini view, with a context over its values, when it has one.
fn with_mini<R>(
    p: *const clap_plugin_t,
    f: impl FnOnce(&mut dyn crate::MiniView, &EditorContext) -> R,
) -> Option<R> {
    let pl = unsafe { from(p) };
    let mut mini = pl.mini_view.lock().unwrap_or_else(|e| e.into_inner());
    let context = EditorContext::new(pl.shared.clone());
    mini.as_deref_mut().map(|m| f(m, &context))
}

unsafe extern "C" fn mini_has(p: *const clap_plugin_t) -> bool {
    unsafe { from(p) }.entry.def.mini_view.is_some()
}

unsafe extern "C" fn mini_is_live(p: *const clap_plugin_t) -> bool {
    with_mini(p, |m, _| m.is_live()).unwrap_or(false)
}

unsafe extern "C" fn mini_render(
    p: *const clap_plugin_t,
    pixels: *mut u8,
    width: u32,
    height: u32,
    stride: u32,
    background_argb: u32,
) -> bool {
    if pixels.is_null() || width == 0 || height == 0 || (stride as usize) < width as usize * 4 {
        return false;
    }
    // SAFETY: the host gives `height * stride` bytes.
    let buf = unsafe { std::slice::from_raw_parts_mut(pixels, height as usize * stride as usize) };
    with_mini(p, |m, c| {
        m.render(c, buf, width, height, stride as usize, background_argb)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn mini_handle_at(
    p: *const clap_plugin_t,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
) -> i32 {
    if width == 0 || height == 0 {
        return -1;
    }
    with_mini(p, |m, c| m.handle_at(c, width, height, x, y))
        .flatten()
        .unwrap_or(-1)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn mini_drag_to(
    p: *const clap_plugin_t,
    handle: i32,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    out_keys: *mut *const c_char,
    out_values: *mut f64,
    max: u32,
) -> u32 {
    if out_keys.is_null() || out_values.is_null() || max == 0 || width == 0 || height == 0 {
        return 0;
    }
    let Some(pairs) = with_mini(p, |m, c| m.drag_to(c, handle, width, height, x, y)) else {
        return 0;
    };
    let pl = unsafe { from(p) };
    // The keys live in the plugin until the next drag replaces them.
    let mut keys = pl.mini_keys.lock().unwrap_or_else(|e| e.into_inner());
    *keys = pairs
        .iter()
        .take(max as usize)
        .map(|(k, _)| CString::new(*k).unwrap_or_default())
        .collect();
    for (i, (key, (_, value))) in keys.iter().zip(&pairs).enumerate() {
        // SAFETY: the host gives room for `max` of each; `i < max`.
        unsafe {
            *out_keys.add(i) = key.as_ptr();
            *out_values.add(i) = *value;
        }
    }
    keys.len() as u32
}

pub(super) static THEME: ext::clap_plugin_zonus_theme_t = ext::clap_plugin_zonus_theme_t {
    changed: Some(theme_changed),
};

/// The host's theme changed: the revision an editor polls moves, so it re-reads at its next poll.
unsafe extern "C" fn theme_changed(p: *const clap_plugin_t) {
    unsafe { from(p) }
        .shared
        .theme_changes
        .fetch_add(1, Ordering::AcqRel);
}

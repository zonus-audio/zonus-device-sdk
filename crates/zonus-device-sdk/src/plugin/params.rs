//! `clap.params`: plain values, ids from the stable keys.

use super::*;

pub(super) static PARAMS: clap_plugin_params_t = clap_plugin_params_t {
    count: Some(params_count),
    get_info: Some(params_info),
    get_value: Some(params_value),
    value_to_text: Some(params_to_text),
    text_to_value: Some(params_from_text),
    flush: Some(params_flush),
};

unsafe extern "C" fn params_count(p: *const clap_plugin_t) -> u32 {
    unsafe { from(p) }.params().len() as u32
}

unsafe extern "C" fn params_info(
    p: *const clap_plugin_t,
    index: u32,
    info: *mut clap_param_info_t,
) -> bool {
    let pl = unsafe { from(p) };
    let Some(spec) = pl.params().get(index as usize) else {
        return false;
    };
    if info.is_null() {
        return false;
    }
    // SAFETY: the host gives room for one info.
    let info = unsafe { &mut *info };
    *info = unsafe { std::mem::zeroed() };
    info.id = crate::param::param_id(spec.key);
    info.flags = if spec.automatable {
        CLAP_PARAM_IS_AUTOMATABLE
    } else {
        0
    };
    // A choice and a switch are stepped; an int is not announced so (its own range rounds it), which
    // hosts have been told since the first release.
    if matches!(
        spec.kind,
        crate::param::ParamKind::Choice | crate::param::ParamKind::Bool
    ) {
        info.flags |= CLAP_PARAM_IS_STEPPED;
    }
    if spec.kind == crate::param::ParamKind::Choice {
        info.flags |= CLAP_PARAM_IS_ENUM;
    }
    let name = CString::new(spec.name).unwrap_or_default();
    copy_name(&mut info.name, &name);
    // The ends as a value there is held, so that no value the host reads lies outside them.
    info.min_value = f64::from(spec.min as f32);
    info.max_value = f64::from(spec.max as f32);
    info.default_value = spec.default;
    true
}

unsafe extern "C" fn params_value(p: *const clap_plugin_t, id: clap_id, out: *mut f64) -> bool {
    let pl = unsafe { from(p) };
    match pl.index_of(id) {
        Some(i) if !out.is_null() => {
            unsafe { *out = pl.value(i) };
            true
        }
        _ => false,
    }
}

unsafe extern "C" fn params_to_text(
    p: *const clap_plugin_t,
    id: clap_id,
    value: f64,
    out: *mut c_char,
    capacity: u32,
) -> bool {
    let pl = unsafe { from(p) };
    let Some(i) = pl.index_of(id) else {
        return false;
    };
    if out.is_null() || capacity == 0 {
        return false;
    }
    let text = CString::new(pl.params()[i].text(value)).unwrap_or_default();
    let bytes = text.as_bytes_with_nul();
    let n = bytes.len().min(capacity as usize);
    // SAFETY: the host gives `capacity` bytes; the last is always the NUL.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr().cast(), out, n);
        *out.add(n - 1) = 0;
    }
    true
}

unsafe extern "C" fn params_from_text(
    p: *const clap_plugin_t,
    id: clap_id,
    text: *const c_char,
    out: *mut f64,
) -> bool {
    let pl = unsafe { from(p) };
    let Some(i) = pl.index_of(id) else {
        return false;
    };
    if text.is_null() || out.is_null() {
        return false;
    }
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    match pl.params()[i].parse(&text) {
        Some(v) => {
            unsafe { *out = v };
            true
        }
        None => false,
    }
}

unsafe extern "C" fn params_flush(
    p: *const clap_plugin_t,
    input: *const clap_input_events_t,
    out: *const clap_output_events_t,
) {
    let pl = unsafe { from(p) };
    // What the editor did, before what the host sends now.
    unsafe { pl.shared.emit_edits(out) };
    let Some(list) = (unsafe { input.as_ref() }) else {
        return;
    };
    let (Some(size), Some(get)) = (list.size, list.get) else {
        return;
    };
    for i in 0..unsafe { size(input) } {
        if let Some(e) = unsafe { get(input, i).as_ref() } {
            apply_param_event(pl, e);
        }
    }
}

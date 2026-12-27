//! `clap.audio-ports`, `clap.configurable-audio-ports` and `clap.note-ports`, as the C++ bundle
//! answers them: input 0 is the main bus (in place with output 0), inputs 1.. the sidechains, stereo.

use super::*;

pub(super) static AUDIO_PORTS: clap_plugin_audio_ports_t = clap_plugin_audio_ports_t {
    count: Some(ports_count),
    get: Some(ports_get),
};

unsafe extern "C" fn ports_count(p: *const clap_plugin_t, is_input: bool) -> u32 {
    let pl = unsafe { from(p) };
    1 + if is_input {
        pl.sidechain_names.len() as u32
    } else {
        0
    }
}

unsafe extern "C" fn ports_get(
    p: *const clap_plugin_t,
    index: u32,
    is_input: bool,
    info: *mut clap_audio_port_info_t,
) -> bool {
    let pl = unsafe { from(p) };
    if info.is_null() || index >= unsafe { ports_count(p, is_input) } {
        return false;
    }
    let (name, channels) = match index {
        0 => (
            if is_input { c"Input" } else { c"Output" },
            pl.main_channels() as u32,
        ),
        i => (
            pl.sidechain_names[i as usize - 1].as_c_str(),
            crate::SIDECHAIN_CHANNELS as u32,
        ),
    };
    // SAFETY: the host gives room for one info.
    let info = unsafe { &mut *info };
    *info = unsafe { std::mem::zeroed() };
    info.id = index; // ids may overlap between inputs and outputs
    copy_name(&mut info.name, name);
    info.flags = if index == 0 {
        CLAP_AUDIO_PORT_IS_MAIN
    } else {
        0
    };
    info.channel_count = channels;
    // A wider bus names no speakers: which loudspeaker a channel feeds is the device's business.
    info.port_type = match channels {
        1 => CLAP_PORT_MONO.as_ptr().cast(),
        2 => CLAP_PORT_STEREO.as_ptr().cast(),
        _ => std::ptr::null(),
    };
    // The main bus works in place.
    info.in_place_pair = if index == 0 { 0 } else { CLAP_INVALID_ID };
    true
}

pub(super) fn copy_name<const N: usize>(dst: &mut [c_char; N], src: &CStr) {
    let bytes = src.to_bytes();
    let n = bytes.len().min(N - 1);
    for (d, s) in dst.iter_mut().zip(&bytes[..n]) {
        *d = *s as c_char;
    }
    dst[n] = 0;
}

pub(super) static CONFIGURABLE_PORTS: clap_plugin_configurable_audio_ports_t =
    clap_plugin_configurable_audio_ports_t {
        can_apply_configuration: Some(can_apply),
        apply_configuration: Some(apply),
    };

/// The main bus's width the requests ask for (unchanged when they leave it alone), or `None` when
/// one cannot be met. A request for either side of the main bus sets both, since a device works in
/// place; a sidechain stays stereo.
fn requested_width(
    pl: &Plugin,
    requests: *const clap_audio_port_configuration_request_t,
    count: u32,
) -> Option<u32> {
    if pl.active.load(Ordering::Acquire) || (requests.is_null() && count > 0) {
        return None;
    }
    let requests = if count == 0 {
        &[][..]
    } else {
        // SAFETY: the host gives `count` requests.
        unsafe { std::slice::from_raw_parts(requests, count as usize) }
    };
    let mut width = pl.main_channels.load(Ordering::Relaxed);
    for r in requests {
        let ports = if r.is_input {
            1 + pl.sidechain_names.len() as u32
        } else {
            1
        };
        if r.port_index >= ports {
            return None;
        }
        if r.port_index == 0 {
            if !pl.entry.def.main_bus.allows(r.channel_count) {
                return None;
            }
            width = r.channel_count;
        } else if r.channel_count as usize != crate::SIDECHAIN_CHANNELS {
            return None;
        }
    }
    Some(width)
}

unsafe extern "C" fn can_apply(
    p: *const clap_plugin_t,
    requests: *const clap_audio_port_configuration_request_t,
    count: u32,
) -> bool {
    requested_width(unsafe { from(p) }, requests, count).is_some()
}

unsafe extern "C" fn apply(
    p: *const clap_plugin_t,
    requests: *const clap_audio_port_configuration_request_t,
    count: u32,
) -> bool {
    let pl = unsafe { from(p) };
    let Some(width) = requested_width(pl, requests, count) else {
        return false;
    };
    pl.main_channels.store(width, Ordering::Relaxed);
    // SAFETY: deactivated (checked above), so the audio thread is not in the processor.
    unsafe { (*pl.audio.get()).processor.configure(width as usize) };
    true
}

pub(super) static NOTE_PORTS: clap_plugin_note_ports_t = clap_plugin_note_ports_t {
    count: Some(note_ports_count),
    get: Some(note_ports_get),
};

unsafe extern "C" fn note_ports_count(p: *const clap_plugin_t, is_input: bool) -> u32 {
    let def = unsafe { from(p) }.entry.def;
    u32::from(if is_input { def.midi_in } else { def.midi_out })
}

unsafe extern "C" fn note_ports_get(
    p: *const clap_plugin_t,
    index: u32,
    is_input: bool,
    info: *mut clap_note_port_info_t,
) -> bool {
    if info.is_null() || index >= unsafe { note_ports_count(p, is_input) } {
        return false;
    }
    // SAFETY: the host gives room for one info.
    let info = unsafe { &mut *info };
    *info = unsafe { std::mem::zeroed() };
    info.id = 0;
    // CLAP notes are what arrive; MIDI is understood too, because a host may only speak that.
    info.supported_dialects = CLAP_NOTE_DIALECT_CLAP | CLAP_NOTE_DIALECT_MIDI;
    info.preferred_dialect = CLAP_NOTE_DIALECT_CLAP;
    copy_name(
        &mut info.name,
        if is_input { c"Notes In" } else { c"Notes Out" },
    );
    true
}

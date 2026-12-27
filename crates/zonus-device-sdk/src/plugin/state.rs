//! `clap.state` ([`crate::State`]), `clap.latency` and `clap.tail`.

use super::*;

pub(super) static STATE: clap_plugin_state_t = clap_plugin_state_t {
    save: Some(state_save),
    load: Some(state_load),
};

unsafe extern "C" fn state_save(p: *const clap_plugin_t, stream: *const clap_ostream_t) -> bool {
    let pl = unsafe { from(p) };
    let Some(write) = (unsafe { stream.as_ref() }).and_then(|s| s.write) else {
        return false;
    };
    let blob = pl.shared.state().to_bytes();
    let mut written = 0;
    while written < blob.len() {
        let n = unsafe {
            write(
                stream,
                blob[written..].as_ptr().cast(),
                (blob.len() - written) as u64,
            )
        };
        if n <= 0 {
            return false;
        }
        written += n as usize;
    }
    true
}

unsafe extern "C" fn state_load(p: *const clap_plugin_t, stream: *const clap_istream_t) -> bool {
    let pl = unsafe { from(p) };
    let Some(read) = (unsafe { stream.as_ref() }).and_then(|s| s.read) else {
        return false;
    };
    let mut blob = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = unsafe { read(stream, chunk.as_mut_ptr().cast(), chunk.len() as u64) };
        if n < 0 {
            return false;
        }
        if n == 0 {
            break;
        }
        blob.extend_from_slice(&chunk[..n as usize]);
    }
    let state = match State::from_bytes_for(pl.entry.def.id, &blob) {
        Ok(state) => state,
        Err(why) => {
            log_warning(pl, &format!("{}: {why}.", pl.entry.def.name));
            return false;
        }
    };
    pl.shared.restore(state);
    // While active, what the device prepares of the state reaches its processor at the next block.
    pl.shared.prepare_for_next_block();
    notify_values_changed(pl);
    true
}

/// Tells the host's log, where it has one (`clap.log`).
fn log_warning(pl: &Plugin, text: &str) {
    if let Some(log) = pl
        .host_extension::<clap_host_log_t>(CLAP_EXT_LOG)
        .and_then(|l| l.log)
        && let Ok(text) = CString::new(text)
    {
        // SAFETY: the host's own function, with its own pointer and a text live for the call.
        unsafe {
            log(
                pl.host,
                CLAP_LOG_WARNING as clap_log_severity,
                text.as_ptr(),
            )
        };
    }
}

fn notify_values_changed(pl: &Plugin) {
    let Some(get) = (unsafe { pl.host.as_ref() }).and_then(|h| h.get_extension) else {
        return;
    };
    let ptr = unsafe { get(pl.host, CLAP_EXT_PARAMS.as_ptr().cast()) } as *const clap_host_params_t;
    if let Some(rescan) = (unsafe { ptr.as_ref() }).and_then(|e| e.rescan) {
        unsafe { rescan(pl.host, CLAP_PARAM_RESCAN_VALUES as clap_param_rescan_flags) };
    }
}

pub(super) static LATENCY: clap_plugin_latency_t = clap_plugin_latency_t {
    get: Some(latency_get),
};

/// What the host was last told: read from the processor at `activate` and after each block, never
/// from here, because the audio thread owns the processor.
unsafe extern "C" fn latency_get(p: *const clap_plugin_t) -> u32 {
    unsafe { from(p) }.latency.load(Ordering::Relaxed)
}

pub(super) static TAIL: clap_plugin_tail_t = clap_plugin_tail_t {
    get: Some(tail_get),
};

/// What the processor's values gave at `activate` and after the last block (`tail_samples`): CLAP
/// asks from either thread, and the audio thread may not allocate a copy of the values to ask.
unsafe extern "C" fn tail_get(p: *const clap_plugin_t) -> u32 {
    unsafe { from(p) }.tail.load(Ordering::Relaxed)
}

/// The tail with `values` at `rate`, in samples; `u32::MAX` is CLAP's infinite, as the C++ bundle
/// answers a tail that does not fit.
pub(super) fn tail_samples(
    def: &crate::DeviceDef,
    processor: &dyn crate::Processor,
    values: &[f64],
    rate: f64,
) -> u32 {
    let seconds = processor
        .tail_seconds(values)
        .or_else(|| def.tail.map(|tail| tail(values)));
    let samples = seconds.unwrap_or(0.0) * rate;
    if !samples.is_finite() || samples >= f64::from(i32::MAX) {
        u32::MAX
    } else if samples <= 0.0 {
        0
    } else {
        samples.ceil() as u32
    }
}

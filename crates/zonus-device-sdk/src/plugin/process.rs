//! `process`: the host's buffers and events onto the processor, a piece at a time.

use super::*;

// --- process -----------------------------------------------------------------------------------

pub(super) fn apply_param_event(pl: &Plugin, e: &clap_event_header_t) {
    if e.space_id == CLAP_CORE_EVENT_SPACE_ID
        && e.type_ == CLAP_EVENT_PARAM_VALUE as u16
        && e.size as usize >= size_of::<clap_event_param_value_t>()
    {
        // SAFETY: the header says it is a param-value event of at least that size.
        let ev = unsafe { &*(e as *const clap_event_header_t).cast::<clap_event_param_value_t>() };
        if let Some(i) = pl.index_of(ev.param_id) {
            pl.set_value(i, ev.value);
        }
    }
}

/// The notes and MIDI a CLAP event carries, as the messages the C++ devices are given: a note on is
/// at least velocity 1 (at 0 it would be a note off), a note off or choke with a key is a note off,
/// and one with no key is all-notes-off, on every channel when the channel is a wildcard.
fn push_note_event(out: &mut Vec<MidiEvent>, e: &clap_event_header_t, offset: u32) {
    if e.space_id != CLAP_CORE_EVENT_SPACE_ID {
        return;
    }
    let push = |out: &mut Vec<MidiEvent>, data: [u8; 3]| {
        // A full list drops the message rather than allocate on the audio thread.
        if out.len() < out.capacity() {
            out.push(MidiEvent { offset, data });
        }
    };
    let channel_of = |ch: i16| (i32::from(ch) + 1).clamp(1, 16) as u8 - 1;
    let ty = u32::from(e.type_);
    if ty == CLAP_EVENT_NOTE_ON && e.size as usize >= size_of::<clap_event_note_t>() {
        // SAFETY: the header says it is a note event of at least that size.
        let n = unsafe { &*(e as *const clap_event_header_t).cast::<clap_event_note_t>() };
        if (0..128).contains(&n.key) {
            let velocity = ((n.velocity * 127.0).round() as i32).clamp(1, 127) as u8;
            push(out, [0x90 | channel_of(n.channel), n.key as u8, velocity]);
        }
    } else if (ty == CLAP_EVENT_NOTE_OFF || ty == CLAP_EVENT_NOTE_CHOKE)
        && e.size as usize >= size_of::<clap_event_note_t>()
    {
        // SAFETY: as above.
        let n = unsafe { &*(e as *const clap_event_header_t).cast::<clap_event_note_t>() };
        let channels = if n.channel < 0 {
            0..16u8
        } else {
            channel_of(n.channel)..channel_of(n.channel) + 1
        };
        for channel in channels {
            if (0..128).contains(&n.key) {
                let velocity = ((n.velocity * 127.0).round() as i32).clamp(0, 127) as u8;
                push(out, [0x80 | channel, n.key as u8, velocity]);
            } else {
                push(out, [0xB0 | channel, 123, 0]);
            }
        }
    } else if ty == CLAP_EVENT_NOTE_EXPRESSION
        && e.size as usize >= size_of::<clap_event_note_expression_t>()
    {
        // SAFETY: as above.
        let n =
            unsafe { &*(e as *const clap_event_header_t).cast::<clap_event_note_expression_t>() };
        // A note's pressure is the polyphonic aftertouch MIDI says it with; the rest is not used yet.
        if n.expression_id == CLAP_NOTE_EXPRESSION_PRESSURE as clap_note_expression
            && (0..128).contains(&n.key)
        {
            let pressure = ((n.value * 127.0).round() as i32).clamp(0, 127) as u8;
            push(
                out,
                [0xA0 | channel_of(n.channel.max(0)), n.key as u8, pressure],
            );
        }
    } else if ty == CLAP_EVENT_MIDI && e.size as usize >= size_of::<clap_event_midi_t>() {
        // SAFETY: as above.
        let m = unsafe { &*(e as *const clap_event_header_t).cast::<clap_event_midi_t>() };
        push(out, m.data);
    }
}

/// The host's transport as the position at the current sample (the C++ bundle's `PlayHead::set`):
/// none given is no tempo, no timeline, no signature, stopped. `exact` is the host's unrounded
/// position for this transport (`transport/1`), when it offers one: the beats are then its `double`
/// rather than the fixed-point `song_pos_beats`, which is a sample away on a beat grid.
fn take_transport(
    a: &mut Audio,
    t: Option<&clap_event_transport_t>,
    exact: Option<&ext::clap_zonus_transport_t>,
) {
    let t = t.map(|t| (t, |flag: u32| t.flags & flag != 0));
    a.tempo = t
        .filter(|(_, has)| has(CLAP_TRANSPORT_HAS_TEMPO))
        .map_or(0.0, |(t, _)| t.tempo);
    a.position = t
        .filter(|(_, has)| has(CLAP_TRANSPORT_HAS_BEATS_TIMELINE))
        .map_or(f64::NAN, |(t, _)| {
            exact.map_or(t.song_pos_beats as f64 / CLAP_BEATTIME_FACTOR as f64, |e| {
                e.song_pos_beats
            })
        });
    a.signature = t
        .filter(|(_, has)| has(CLAP_TRANSPORT_HAS_TIME_SIGNATURE))
        .map(|(t, _)| (i32::from(t.tsig_num), i32::from(t.tsig_denom)));
    a.playing = t.is_some_and(|(_, has)| has(CLAP_TRANSPORT_IS_PLAYING));
}

/// Moves the position on by a piece of `frames`, as far as a running transport moves, in the C++
/// bundle's arithmetic (`PlayHead::advance`: the seconds first, then the beats), so a device that
/// asks where a piece begins is told the same quarter note to the last bit.
fn advance_transport(a: &mut Audio, frames: u32) {
    if !a.playing || frames == 0 || a.sample_rate <= 0.0 || !a.position.is_finite() {
        return;
    }
    if a.tempo > 0.0 {
        let seconds = f64::from(frames) / a.sample_rate;
        a.position += seconds * a.tempo / 60.0;
    }
}

fn splits_block(e: &clap_event_header_t) -> bool {
    e.space_id == CLAP_CORE_EVENT_SPACE_ID
        && (e.type_ == CLAP_EVENT_PARAM_VALUE as u16 || e.type_ == CLAP_EVENT_TRANSPORT as u16)
}

pub(super) unsafe extern "C" fn process(
    p: *const clap_plugin_t,
    pr: *const clap_process_t,
) -> clap_process_status {
    let pl = unsafe { from(p) };
    let pr = unsafe { &*pr };
    let _ftz = crate::denormals::FlushToZero::new();
    let _rt = crate::rt_guard::InProcess::enter();
    // SAFETY: only the audio thread is in `process`.
    let a = unsafe { &mut *pl.audio.get() };
    let frames = pr.frames_count.min(a.max_frames);
    // SAFETY: the host's struct lives as long as the plugin and is written only before this call
    // (`transport/1`); it holds for this call only when it says so by its steady time, and a call
    // with none (-1) can match nothing.
    let exact = unsafe { pl.exact_transport.load(Ordering::Acquire).as_ref() }
        .filter(|e| pr.steady_time >= 0 && e.steady_time == pr.steady_time);
    // SAFETY: the transport, when given, is live for the call.
    take_transport(a, unsafe { pr.transport.as_ref() }, exact);

    // The host's bypass (`bypass/1`), read once per call: from this call on every piece runs the
    // processor's bypassed path and the audio passes as it came.
    let bypassed = pl.bypassed.load(Ordering::Acquire);

    // SAFETY: the host's event list is live for the call.
    let events = unsafe { pr.in_events.as_ref() };
    let count = events
        .and_then(|l| l.size)
        .map_or(0, |size| unsafe { size(pr.in_events) });
    let get = |i: u32| -> &clap_event_header_t {
        let l = events.expect("a count was read from it");
        unsafe { &*l.get.expect("an input list has get")(pr.in_events, i) }
    };

    // What the editor did since the last block happened before this one.
    unsafe { pl.shared.emit_edits(pr.out_events) };
    // The newest prepared state, before the signals and the first piece; what the processor gives
    // back is freed off the audio thread: by the main thread, which is asked to run, or the next
    // publish.
    if pl
        .shared
        .handover
        .deliver(|prepared| a.processor.receive(prepared))
        && let Some(callback) = (unsafe { pl.host.as_ref() }).and_then(|h| h.request_callback)
    {
        // SAFETY: [thread-safe] by CLAP.
        unsafe { callback(pl.host) };
    }
    let mut raised = pl.shared.signals.swap(0, Ordering::AcqRel);
    while raised != 0 {
        let n = raised.trailing_zeros();
        a.processor.signal(n);
        raised &= raised - 1;
    }

    let (mut next, mut pos) = (0u32, 0u32);
    while pos < frames {
        a.midi.clear();
        let mut end = frames;
        while next < count {
            let e = get(next);
            let t = e.time.min(frames - 1);
            if splits_block(e) {
                if t > pos {
                    end = t;
                    break;
                }
                if e.type_ == CLAP_EVENT_TRANSPORT as u16 {
                    if e.size as usize >= size_of::<clap_event_transport_t>() {
                        // SAFETY: the header says it is a transport event of at least that size.
                        let t = unsafe {
                            &*(e as *const clap_event_header_t).cast::<clap_event_transport_t>()
                        };
                        // An event of the list is CLAP's alone: `transport/1` covers the call's own.
                        take_transport(a, Some(t), None);
                    }
                } else {
                    apply_param_event(pl, e);
                }
            } else if pl.entry.def.midi_in {
                push_note_event(&mut a.midi, e, t - pos);
            }
            next += 1;
        }
        a.midi_out.clear();
        run_piece(pl, a, pr, pos, end - pos, bypassed);
        if !a.midi_out.is_empty() {
            unsafe { send_notes(&a.midi_out, pr.out_events, pos) };
        }
        advance_transport(a, end - pos);
        pos = end;
    }
    unsafe { pl.shared.emit_edits(pr.out_events) };
    note_latency_change(pl, a);
    if pl.entry.def.tail.is_some() && frames > 0 {
        let tail = super::tail_samples(pl.entry.def, &*a.processor, &a.snapshot, a.sample_rate);
        if pl.tail.swap(tail, Ordering::Relaxed) != tail
            && let Some(changed) = pl
                .host_extension::<clap_host_tail_t>(CLAP_EXT_TAIL)
                .and_then(|extension| extension.changed)
        {
            unsafe { changed(pl.host) };
        }
    }
    CLAP_PROCESS_CONTINUE as clap_process_status
}

/// A latency the processor moved to while active: told the host from the main thread (`on_main_thread`).
fn note_latency_change(pl: &Plugin, a: &mut Audio) {
    let now = a.processor.latency();
    let changed = now != pl.latency.load(Ordering::Relaxed);
    if changed {
        pl.latency.store(now, Ordering::Relaxed);
    }
    if a.processor.take_restart_request() || changed {
        pl.latency_changed.store(true, Ordering::Release);
        if let Some(callback) = (unsafe { pl.host.as_ref() }).and_then(|h| h.request_callback) {
            // SAFETY: [thread-safe] by CLAP.
            unsafe { callback(pl.host) };
        }
    }
}

/// The device's notes as CLAP events, as the C++ bundle sends them: a note on or off as a CLAP
/// note (no note id, port 0), anything else of three bytes or fewer as MIDI.
///
/// # Safety
/// `out` is the host's live output list, or null.
unsafe fn send_notes(notes: &[MidiEvent], out: *const clap_output_events_t, start: u32) {
    let Some(push) = (unsafe { out.as_ref() }).and_then(|o| o.try_push) else {
        return;
    };
    for n in notes {
        let time = start + n.offset;
        if n.is_note_on() || n.is_note_off() {
            let e = clap_event_note_t {
                header: clap_event_header_t {
                    size: size_of::<clap_event_note_t>() as u32,
                    time,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: if n.is_note_on() {
                        CLAP_EVENT_NOTE_ON
                    } else {
                        CLAP_EVENT_NOTE_OFF
                    } as u16,
                    flags: 0,
                },
                note_id: -1,
                port_index: 0,
                channel: i16::from(n.channel()),
                key: i16::from(n.data[1]),
                velocity: f64::from(n.data[2]) / 127.0,
            };
            unsafe { push(out, &e.header) };
        } else {
            let e = clap_event_midi_t {
                header: clap_event_header_t {
                    size: size_of::<clap_event_midi_t>() as u32,
                    time,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: CLAP_EVENT_MIDI as u16,
                    flags: 0,
                },
                port_index: 0,
                data: n.data,
            };
            unsafe { push(out, &e.header) };
        }
    }
}

/// `len` frames from `start` of a host port's channels into `dst`: a channel the host did not give
/// is silence, and extra ones it gave are not the device's.
fn copy_in(dst: &mut [Vec<f32>], port: Option<&clap_audio_buffer_t>, start: usize, len: usize) {
    for (c, d) in dst.iter_mut().enumerate() {
        let src = port
            .filter(|b| !b.data32.is_null() && (c as u32) < b.channel_count)
            .map(|b| unsafe { *b.data32.add(c) })
            .filter(|ptr| !ptr.is_null());
        match src {
            // SAFETY: the buffer holds `frames_count` samples and `start + len` is within it.
            Some(ptr) => {
                d[..len].copy_from_slice(unsafe { std::slice::from_raw_parts(ptr.add(start), len) })
            }
            None => d[..len].fill(0.0),
        }
    }
}

fn run_piece(
    pl: &Plugin,
    a: &mut Audio,
    pr: &clap_process_t,
    start: u32,
    len: u32,
    bypassed: bool,
) {
    if len == 0 {
        return;
    }
    let (start, len) = (start as usize, len as usize);
    // SAFETY: the host gives `audio_inputs_count` buffers at `audio_inputs`.
    let port = |i: usize| {
        (i < pr.audio_inputs_count as usize && !pr.audio_inputs.is_null())
            .then(|| unsafe { &*pr.audio_inputs.add(i) })
    };
    copy_in(&mut a.scratch, port(0), start, len);
    pl.shared.input.push(&a.scratch, len);
    for (i, side) in a.side.chunks_mut(crate::SIDECHAIN_CHANNELS).enumerate() {
        copy_in(side, port(i + 1), start, len);
    }
    for (i, v) in a.snapshot.iter_mut().enumerate() {
        *v = pl.value(i);
    }
    let mut block = Block::new(
        &mut a.scratch,
        len,
        &a.side,
        &a.midi,
        &mut a.midi_out,
        &pl.shared.reports,
        Transport {
            tempo: a.tempo,
            position: a.position,
            playing: a.playing,
            signature: a.signature,
        },
    );
    if bypassed {
        a.processor.process_bypassed(&mut block, &a.snapshot);
    } else {
        a.processor.process(&mut block, &a.snapshot);
    }
    pl.shared.output.push(&a.scratch, len);
    if pr.audio_outputs_count == 0 || pr.audio_outputs.is_null() {
        return;
    }
    // SAFETY: as for the inputs.
    let out = unsafe { &*pr.audio_outputs };
    if out.data32.is_null() {
        return;
    }
    for c in 0..out.channel_count as usize {
        let ptr = unsafe { *out.data32.add(c) };
        if ptr.is_null() {
            continue;
        }
        let dst = unsafe { std::slice::from_raw_parts_mut(ptr.add(start), len) };
        match a.scratch.get(c) {
            Some(src) => dst.copy_from_slice(&src[..len]),
            None => dst.fill(0.0),
        }
    }
}

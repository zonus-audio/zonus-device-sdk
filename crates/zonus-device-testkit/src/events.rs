//! The events of a block: what goes in (parameters, notes, MIDI) as the CLAP list a host hands in,
//! and what comes out (the device's notes) as a list that never allocates while the device pushes.

use zonus_clap_sys::*;

/// A value for parameter `id` at frame `time` of a block.
#[derive(Clone, Copy, Debug)]
pub struct ParamEvent {
    pub time: u32,
    pub id: u32,
    pub value: f64,
}

/// One input event in a block, in the order a host would deliver it.
enum Ev {
    Param(clap_event_param_value_t),
    Note(clap_event_note_t),
    Midi(clap_event_midi_t),
}

impl Ev {
    fn time(&self) -> u32 {
        match self {
            Ev::Param(e) => e.header.time,
            Ev::Note(e) => e.header.time,
            Ev::Midi(e) => e.header.time,
        }
    }

    fn header(&self) -> *const clap_event_header_t {
        match self {
            Ev::Param(e) => &e.header,
            Ev::Note(e) => &e.header,
            Ev::Midi(e) => &e.header,
        }
    }
}

/// A key going down or up at frame `time` of a block, on channel 0.
#[derive(Clone, Copy, Debug)]
pub struct NoteEvent {
    pub time: u32,
    pub on: bool,
    pub key: i16,
    /// 0..=1, as CLAP has it.
    pub velocity: f64,
}

/// A raw MIDI message (a pitch bend, a controller, pressure) at frame `time` of a block.
#[derive(Clone, Copy, Debug)]
pub struct MidiMsg {
    pub time: u32,
    pub data: [u8; 3],
}

/// The events as the CLAP list a host hands in, ordered by time (parameters before notes at the
/// same frame).
pub(crate) struct EventList {
    events: Vec<Ev>,
    list: clap_input_events_t,
}

impl EventList {
    pub fn new(params: &[ParamEvent], notes: &[NoteEvent], midi: &[MidiMsg]) -> Box<EventList> {
        let mut events: Vec<Ev> = params
            .iter()
            .map(|e| {
                Ev::Param(clap_event_param_value_t {
                    header: clap_event_header_t {
                        size: size_of::<clap_event_param_value_t>() as u32,
                        time: e.time,
                        space_id: CLAP_CORE_EVENT_SPACE_ID,
                        type_: CLAP_EVENT_PARAM_VALUE as u16,
                        flags: 0,
                    },
                    param_id: e.id,
                    cookie: std::ptr::null_mut(),
                    note_id: -1,
                    port_index: -1,
                    channel: -1,
                    key: -1,
                    value: e.value,
                })
            })
            .collect();
        events.extend(notes.iter().map(|e| {
            Ev::Note(clap_event_note_t {
                header: clap_event_header_t {
                    size: size_of::<clap_event_note_t>() as u32,
                    time: e.time,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: if e.on {
                        CLAP_EVENT_NOTE_ON
                    } else {
                        CLAP_EVENT_NOTE_OFF
                    } as u16,
                    flags: 0,
                },
                note_id: -1,
                port_index: 0,
                channel: 0,
                key: e.key,
                velocity: e.velocity,
            })
        }));
        events.extend(midi.iter().map(|m| {
            Ev::Midi(clap_event_midi_t {
                header: clap_event_header_t {
                    size: size_of::<clap_event_midi_t>() as u32,
                    time: m.time,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: CLAP_EVENT_MIDI as u16,
                    flags: 0,
                },
                port_index: 0,
                data: m.data,
            })
        }));
        events.sort_by_key(Ev::time);
        let mut boxed = Box::new(EventList {
            events,
            list: clap_input_events_t {
                ctx: std::ptr::null_mut(),
                size: Some(list_size),
                get: Some(list_get),
            },
        });
        boxed.list.ctx = (&raw mut *boxed).cast();
        boxed
    }

    pub fn as_ptr(&self) -> *const clap_input_events_t {
        &self.list
    }
}

unsafe extern "C" fn list_size(l: *const clap_input_events_t) -> u32 {
    // SAFETY: ctx is the EventList that owns `l`.
    unsafe { (*((*l).ctx as *const EventList)).events.len() as u32 }
}

unsafe extern "C" fn list_get(l: *const clap_input_events_t, i: u32) -> *const clap_event_header_t {
    // SAFETY: as above.
    unsafe { (&(*((*l).ctx as *const EventList)).events)[i as usize].header() }
}

/// A note or MIDI message the device sent at frame `time` of a block: a CLAP note as the MIDI it
/// says (`0x90`/`0x80` with the channel, the key, the velocity scaled to 0..=127), MIDI as it came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutEvent {
    pub time: u32,
    pub data: [u8; 3],
}

/// The output list a block's `process` pushes into; room reserved first, so the device's thread
/// allocates nothing here (the allocation guard would count it against the device).
pub(crate) struct OutputList {
    events: Vec<OutEvent>,
    list: clap_output_events_t,
}

impl OutputList {
    pub fn new() -> Box<OutputList> {
        let mut boxed = Box::new(OutputList {
            events: Vec::with_capacity(16384),
            list: clap_output_events_t {
                ctx: std::ptr::null_mut(),
                try_push: Some(output_push),
            },
        });
        boxed.list.ctx = (&raw mut *boxed).cast();
        boxed
    }

    pub fn as_ptr(&self) -> *const clap_output_events_t {
        &self.list
    }

    /// The events pushed since the last call. The list keeps its room: an empty one in its place
    /// (what `mem::take` leaves) would read as full, and every later block's notes were dropped.
    pub fn take(&mut self) -> Vec<OutEvent> {
        self.events.drain(..).collect()
    }
}

unsafe extern "C" fn output_push(
    l: *const clap_output_events_t,
    e: *const clap_event_header_t,
) -> bool {
    // SAFETY: ctx is the OutputList that owns `l`; `e` is a live event of the size it says.
    let (out, e) = unsafe { (&mut *((*l).ctx as *mut OutputList), &*e) };
    if e.space_id != CLAP_CORE_EVENT_SPACE_ID || out.events.len() == out.events.capacity() {
        return true;
    }
    let ty = u32::from(e.type_);
    let data = if (ty == CLAP_EVENT_NOTE_ON || ty == CLAP_EVENT_NOTE_OFF)
        && e.size as usize >= size_of::<clap_event_note_t>()
    {
        // SAFETY: the header says it is a note event of at least that size.
        let n = unsafe { &*(e as *const clap_event_header_t).cast::<clap_event_note_t>() };
        let status = if ty == CLAP_EVENT_NOTE_ON { 0x90 } else { 0x80 };
        [
            status | (n.channel.clamp(0, 15) as u8),
            n.key.clamp(0, 127) as u8,
            (n.velocity * 127.0).round().clamp(0.0, 127.0) as u8,
        ]
    } else if ty == CLAP_EVENT_MIDI && e.size as usize >= size_of::<clap_event_midi_t>() {
        // SAFETY: as above.
        unsafe { (*(e as *const clap_event_header_t).cast::<clap_event_midi_t>()).data }
    } else {
        return true; // parameter gestures and values: not what a test of the audio asks about
    };
    out.events.push(OutEvent { time: e.time, data });
    true
}

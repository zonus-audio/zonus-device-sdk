//! What a device is, to the plugin layer: its definition and the processor that runs its audio.

use std::any::Any;

use crate::editor::EditorFactory;
use crate::param::ParamSpec;
use crate::reports::Reports;
use crate::state::State;

/// The widest main bus a device may have: the widest track the DAW has (`DeviceMainBus::kMaxWidth`).
pub const MAX_MAIN_CHANNELS: u32 = 64;

/// The channels of every sidechain input. The C++ bundle makes each one stereo.
pub const SIDECHAIN_CHANNELS: usize = 2;

/// The audio a processor works on, in place: the main bus's channels, `len` frames of each.
pub struct Block<'a> {
    data: &'a mut [Vec<f32>],
    len: usize,
    /// Every sidechain input's channels, input by input, `SIDECHAIN_CHANNELS` each; read only.
    side: &'a [Vec<f32>],
    midi: &'a [MidiEvent],
    /// Where the device's own notes go (`DeviceDef::midi_out`); room reserved at activation.
    midi_out: &'a mut Vec<MidiEvent>,
    reports: &'a Reports,
    transport: Transport,
}

/// The host's transport where a piece begins, as the C++ bundle's play-head tells a device: the
/// block's transport, its position moved on by the pieces before this one while it runs (seconds
/// first, then beats, the C++ arithmetic), and taken anew at a transport event inside the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    /// BPM; 0 when the host gives none.
    pub tempo: f64,
    /// Quarter notes into the song; NaN without a beat timeline.
    pub position: f64,
    pub playing: bool,
    /// Numerator and denominator, as the host gives them (not checked), when it gives one.
    pub signature: Option<(i32, i32)>,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            tempo: 0.0,
            position: f64::NAN,
            playing: false,
            signature: None,
        }
    }
}

/// A note or MIDI message for a piece of a block, as the C++ devices receive it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MidiEvent {
    /// Frames into the piece.
    pub offset: u32,
    pub data: [u8; 3],
}

impl MidiEvent {
    /// The status byte without its channel: 0x80 a note off, 0x90 a note on, 0xB0 a controller.
    pub fn kind(&self) -> u8 {
        self.data[0] & 0xF0
    }

    pub fn channel(&self) -> u8 {
        self.data[0] & 0x0F
    }

    /// A note on with a velocity (a note on at 0 is a note off, as MIDI has it).
    pub fn is_note_on(&self) -> bool {
        self.kind() == 0x90 && self.data[2] != 0
    }

    pub fn is_note_off(&self) -> bool {
        self.kind() == 0x80 || (self.kind() == 0x90 && self.data[2] == 0)
    }

    /// A pitch bend, -1.0..=1.0 (14 bits, 8192 the centre).
    pub fn pitch_bend(&self) -> Option<f64> {
        (self.kind() == 0xE0).then(|| {
            (f64::from(i32::from(self.data[2]) << 7 | i32::from(self.data[1])) - 8192.0) / 8192.0
        })
    }

    /// Controller `number` and its value 0..=127.
    pub fn controller(&self) -> Option<(u8, u8)> {
        (self.kind() == 0xB0).then_some((self.data[1], self.data[2]))
    }

    /// Channel pressure (aftertouch for the whole channel), 0..=127.
    pub fn channel_pressure(&self) -> Option<u8> {
        (self.kind() == 0xD0).then_some(self.data[1])
    }

    /// Polyphonic key pressure: (key, pressure).
    pub fn key_pressure(&self) -> Option<(u8, u8)> {
        (self.kind() == 0xA0).then_some((self.data[1], self.data[2]))
    }

    /// Controller 123 (all notes off) or 120 (all sound off).
    pub fn is_all_notes_off(&self) -> bool {
        self.kind() == 0xB0 && (self.data[1] == 123 || self.data[1] == 120)
    }
}

impl<'a> Block<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        data: &'a mut [Vec<f32>],
        len: usize,
        side: &'a [Vec<f32>],
        midi: &'a [MidiEvent],
        midi_out: &'a mut Vec<MidiEvent>,
        reports: &'a Reports,
        transport: Transport,
    ) -> Self {
        Self {
            data,
            len,
            side,
            midi,
            midi_out,
            reports,
            transport,
        }
    }

    /// Where this piece begins in the song, in quarter notes, when the host tells (a host without a
    /// beat timeline does not). What a step sequencer or an arpeggiator locks its grid to.
    pub fn position_beats(&self) -> Option<f64> {
        let p = self.transport.position;
        p.is_finite().then_some(p)
    }

    /// Whether the host's transport is running.
    pub fn is_playing(&self) -> bool {
        self.transport.playing
    }

    /// The host's tempo in beats per minute, when it tells (a host without a transport does not).
    pub fn tempo(&self) -> Option<f64> {
        let t = self.transport.tempo;
        (t > 0.0).then_some(t)
    }

    /// The time signature (numerator, denominator) as the host gives it, when it gives one: what a
    /// metronome finds its downbeat by. Not checked: a zero is the host's, for the device to read.
    pub fn time_signature(&self) -> Option<(i32, i32)> {
        self.transport.signature
    }

    /// The whole transport at this piece.
    pub fn transport(&self) -> Transport {
        self.transport
    }

    /// The notes of this piece, in time order, `offset` frames into it.
    pub fn midi(&self) -> &[MidiEvent] {
        self.midi
    }

    pub fn channels(&self) -> usize {
        self.data.len()
    }

    /// Channel `channel` of sidechain input `input` (both from 0), `frames()` long. A port the host
    /// feeds nothing reads as silence, as in the C++ bundle; `None` only past the device's inputs.
    pub fn sidechain(&self, input: usize, channel: usize) -> Option<&[f32]> {
        (channel < SIDECHAIN_CHANNELS)
            .then(|| self.side.get(input * SIDECHAIN_CHANNELS + channel))
            .flatten()
            .map(|c| &c[..self.len])
    }

    /// Sends a note or MIDI message `event.offset` frames into this piece, on the note output port
    /// (`DeviceDef::midi_out`). A full list drops it rather than allocate.
    pub fn send_midi(&mut self, event: MidiEvent) {
        if self.midi_out.len() < self.midi_out.capacity() {
            self.midi_out.push(event);
        }
    }

    /// The gain reduction now, dB, at most 0 (`DeviceDef::gain_reduction`): what a host's meter
    /// shows through `gain-reduction/1`.
    pub fn set_gain_reduction_db(&self, db: f32) {
        self.reports.set_gain_reduction_db(db);
    }

    /// Publishes `value` in metering slot `slot` (`DeviceDef::meter_slots`) for the editor to draw:
    /// a level, a pitch, a band of a spectrum. Past the slots it is dropped.
    pub fn set_meter(&self, slot: usize, value: f32) {
        self.reports.set_meter(slot, value);
    }

    pub fn frames(&self) -> usize {
        self.len
    }

    pub fn channel_mut(&mut self, c: usize) -> &mut [f32] {
        &mut self.data[c][..self.len]
    }

    /// Every channel in turn.
    pub fn each_channel(&mut self, mut f: impl FnMut(&mut [f32])) {
        let len = self.len;
        for ch in self.data.iter_mut() {
            f(&mut ch[..len]);
        }
    }
}

/// The audio thread's half of a device. Everything here runs in `process`: it takes no lock,
/// allocates nothing and touches no file.
pub trait Processor: Send {
    /// The rate and the largest block, before audio starts; allocate here.
    fn activate(&mut self, _sample_rate: f64, _max_frames: u32) {}

    /// The parameters' plain values when activated, right after [`Processor::activate`]: where a
    /// C++ device's `prepareToPlay` starts what it smooths (a mix, a trim, a pedal) from the value
    /// it reads then, rather than from the first block's.
    fn prime(&mut self, _params: &[f64]) {}
    /// Forget what was heard (the host's `reset`).
    fn reset(&mut self) {}

    /// The main bus's width, before `activate`: the definition's default when the instance is made,
    /// then whatever the host configures (`clap.configurable-audio-ports`). Allocate per channel in
    /// `activate`, not here.
    fn configure(&mut self, _main_channels: usize) {}

    /// Samples the audio is late by. Read after `activate` and after every block: a change while
    /// active is announced to the host, which restarts the device to take it (CLAP allows a latency
    /// to change only while deactivated).
    fn latency(&self) -> u32 {
        0
    }

    /// Requests deactivation and reactivation while continuing to process with the current latency.
    /// The SDK polls this after each block and calls the host on the main thread.
    fn take_restart_request(&mut self) -> bool {
        false
    }

    /// The current tail in seconds, including prepared state. `None` uses the definition's tail.
    /// Queried on the audio thread, so it must neither allocate nor lock.
    fn tail_seconds(&self, _params: &[f64]) -> Option<f64> {
        None
    }

    /// Signal `n`, raised by the editor ([`crate::EditorContext::signal`]) since the last block:
    /// called before the block's first piece, a raised signal once.
    fn signal(&mut self, _n: u32) {}

    /// What [`DeviceDef::prepare`] made of the state off the audio thread (an impulse decoded and
    /// resampled, a table built): called at the start of the first block after it was made, before
    /// the block's signals and first piece, the newest object only (one replaced before a block took
    /// it is freed undelivered). What `activate` prepares it takes there, on the main thread (no
    /// block runs then), after [`Processor::activate`] and before [`Processor::prime`].
    ///
    /// Return what is to be freed, typically the object this one replaces: it is freed off the audio
    /// thread, on the thread that publishes next or the main thread (`on_main_thread`), so nothing
    /// is freed in `process`. Take the object by
    /// `prepared.downcast::<T>()`, which neither allocates nor frees, and on a failed downcast
    /// return the object it gives back (`Err(other) => Some(other)`): `.ok()?` or `return None`
    /// would drop it here, on the audio thread. The default takes nothing and gives the object
    /// back.
    fn receive(&mut self, prepared: Box<dyn Any + Send>) -> Option<Box<dyn Any + Send>> {
        Some(prepared)
    }

    /// One piece of a block with `params` (plain values, in the order of the definition) holding
    /// for all of it. A host's automation splits a block, so a value lands on its own sample.
    fn process(&mut self, block: &mut Block, params: &[f64]);

    /// One bypassed piece: the host bypasses the device (`bypass/1`) and the audio passes as it
    /// came - the SDK copies the input to the output without calling [`Processor::process`] - and
    /// this is what the device keeps running through the bypass: a sweep's LFO, a meter's hold
    /// (C++ `processBlockBypassed`). `params` are the plain values as of the piece and the block's
    /// transport the piece's, as in [`Processor::process`]. The default does nothing: a device with
    /// nothing to keep running.
    fn process_bypassed(&mut self, _block: &mut Block, _params: &[f64]) {}
}

/// A device as the registry lists it.
pub struct DeviceDef {
    /// The registry id a project stores, e.g. `gain`. Frozen.
    pub id: &'static str,
    pub name: &'static str,
    /// The device's category ("Utility", "EQ"…), as the C++ registry files it.
    pub category: &'static str,
    /// CLAP feature names a host files it under, the kind first (`audio-effect`).
    pub features: &'static [&'static str],
    /// Whether it plays notes: a note input port, and MIDI in its blocks.
    pub midi_in: bool,
    /// The parameters, in the order `DeviceContract.inc` pins.
    pub params: &'static [ParamSpec],
    /// A processor for a new instance.
    pub create: fn() -> Box<dyn Processor>,
    /// The factory presets as the JSON bank the C++ devices embed (`resources/presets/<id>.json`):
    /// a `presets` array of `name`, `tags` and a sparse `params` object of plain values by key.
    pub presets: Option<&'static str>,
    /// The editor, when the device has one.
    pub editor: Option<&'static dyn EditorFactory>,
    /// The main bus: its width when made, and whether it takes any width up to
    /// [`MAX_MAIN_CHANNELS`] or only mono and stereo (the C++ `DeviceMainBus`).
    pub main_bus: MainBus,
    /// The sidechain inputs' names, one stereo input port each after the main one. The C++ names:
    /// "Sidechain" for one, "Sidechain 1", "Sidechain 2"… for more.
    pub sidechains: &'static [&'static str],
    /// Whether the device listens to sidechain input `input` (from 0) with these parameter values
    /// (plain, in definition order): `sidechain/1`'s answer. `None` answers no.
    pub sidechain_in_use: Option<fn(params: &[f64], input: usize) -> bool>,
    /// Whether it reports gain reduction (`Block::set_gain_reduction_db`, `gain-reduction/1`).
    pub gain_reduction: bool,
    /// How long it rings after its input stops, seconds, with these parameter values; infinite for
    /// a tail that never ends. `None` is no tail.
    pub tail: Option<fn(params: &[f64]) -> f64>,
    /// Whether it plays notes out: a note output port, and `Block::send_midi`.
    pub midi_out: bool,
    /// Metering slots an editor reads beyond the output ring (`Block::set_meter`).
    pub meter_slots: usize,
    /// Makes the instance's mini view (`mini-view/1`), when the device has one.
    pub mini_view: Option<fn() -> Box<dyn crate::MiniView>>,
    /// Makes what the processor needs of the state beyond its parameters (`State::extra`), off the audio thread: the IR player's impulse decoded and resampled to
    /// `sample_rate`. Run at `activate`, and while active after a state load and after an editor's
    /// `EditorContext::set_extra` (on the editor's thread, the main
    /// thread for an editor in a window); what it returns reaches [`Processor::receive`] at the
    /// next block. A parameter's change does not run it: the processor reads the values it is
    /// given with each piece.
    ///
    /// It may run concurrently with itself: two editors' threads, an editor's beside a state load
    /// or an `activate` on the main thread. It must be reentrant: no unsynchronised statics, nothing
    /// shared but what it is given. Of prepares that overlap, the one that began last wins; an older
    /// one's object is freed unseen, even when the newer one returns `None`.
    ///
    /// `None` hands nothing over, and the processor keeps what it has, at `activate` too: an object
    /// the last activation handed over, made at that activation's rate. A processor whose object
    /// depends on the rate drops it in [`Processor::activate`] (on the main thread, where freeing is
    /// allowed), or `prepare` returns an object that says "empty" rather than `None`. Absent: nothing
    /// is prepared.
    #[allow(clippy::type_complexity)]
    pub prepare:
        Option<fn(state: &State, sample_rate: f64, max_frames: u32) -> Option<Box<dyn Any + Send>>>,
}

/// How wide a device's main bus may be (the C++ `DeviceMainBus`): input equal to output, always.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MainBus {
    pub default_width: u32,
    /// Any width up to [`MAX_MAIN_CHANNELS`] (the surround panner); otherwise mono or stereo.
    pub any_width: bool,
}

impl MainBus {
    pub const STEREO: MainBus = MainBus {
        default_width: 2,
        any_width: false,
    };

    /// Whether the bus may be `channels` wide.
    pub fn allows(&self, channels: u32) -> bool {
        if self.any_width {
            (1..=MAX_MAIN_CHANNELS).contains(&channels)
        } else {
            channels == 1 || channels == 2
        }
    }
}

struct Passthrough;

impl Processor for Passthrough {
    fn process(&mut self, _: &mut Block, _: &[f64]) {}
}

fn passthrough() -> Box<dyn Processor> {
    Box::new(Passthrough)
}

impl DeviceDef {
    /// Every optional field at "none": a definition names what it has and takes the rest from here
    /// (`..DeviceDef::DEFAULTS`). The processor passes its input through.
    pub const DEFAULTS: DeviceDef = DeviceDef {
        id: "",
        name: "",
        category: "",
        features: &[],
        midi_in: false,
        params: &[],
        create: passthrough,
        presets: None,
        editor: None,
        main_bus: MainBus::STEREO,
        sidechains: &[],
        sidechain_in_use: None,
        gain_reduction: false,
        tail: None,
        midi_out: false,
        meter_slots: 0,
        mini_view: None,
        prepare: None,
    };
}

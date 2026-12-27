//! The null-test harness:
//! the same device from two libraries, a reference and a port, driven with the same input,
//! automation, presets, sidechains and notes, block by block, with the peak difference of every
//! case printed. A device's port names its floor and its own cases; the standard ones come from
//! [`Plan::run`].

use std::fmt;

use crate::{Input, Instance, Library, MidiMsg, NoteEvent, OutEvent, ParamEvent, ParamInfo};

pub const RATE: f64 = 48_000.0;
pub const BLOCK: usize = 512;

/// Deterministic noise in -1..1.
pub fn noise(seed: u64, frames: usize) -> Vec<f32> {
    let mut x = seed;
    (0..frames)
        .map(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((x >> 40) as f32 / (1u64 << 23) as f32) - 1.0
        })
        .collect()
}

/// An exponential sine sweep from 20 Hz to 20 kHz at half scale, `frames` long.
pub fn sweep(frames: usize, rate: f64) -> Vec<f32> {
    let (f0, f1) = (20.0f64, 20_000.0f64.min(rate * 0.45));
    let t = frames as f64 / rate;
    let k = (f1 / f0).ln();
    (0..frames)
        .map(|i| {
            let s = i as f64 / rate;
            let phase = 2.0 * std::f64::consts::PI * f0 * t / k * ((s / t * k).exp() - 1.0);
            (0.5 * phase.sin()) as f32
        })
        .collect()
}

/// A unit impulse at frame 0 and silence after.
pub fn impulse(frames: usize) -> Vec<f32> {
    let mut v = vec![0.0; frames];
    if let Some(first) = v.first_mut() {
        *first = 1.0;
    }
    v
}

/// The peak of |a - b| over every channel, dBFS (-inf when identical).
pub fn peak_diff_db(a: &[Vec<f32>], b: &[Vec<f32>]) -> f64 {
    let peak = a
        .iter()
        .zip(b)
        .flat_map(|(x, y)| x.iter().zip(y).map(|(p, q)| (*p as f64 - *q as f64).abs()))
        .fold(0.0, f64::max);
    20.0 * peak.log10()
}

/// The peak of |x| over every channel.
pub fn peak(a: &[Vec<f32>]) -> f32 {
    a.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()))
}

/// A key going down at frame `at` and up at frame `off` of a run, velocity 0..=1.
#[derive(Clone, Copy, Debug)]
pub struct Note {
    pub at: usize,
    pub off: usize,
    pub key: i16,
    pub velocity: f64,
}

/// A raw MIDI message (a controller, an all-notes-off) at a frame of a run.
#[derive(Clone, Copy, Debug)]
pub struct Midi {
    pub frame: usize,
    pub data: [u8; 3],
}

/// What the host's transport reports from the first block of a run: a tempo, a song position in
/// quarter notes that moves on with each block while it plays, and a time signature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostTransport {
    pub tempo: f64,
    pub position: f64,
    pub playing: bool,
    pub signature: Option<(u16, u16)>,
}

impl HostTransport {
    /// Running at `tempo` from `position` in `num`/`den`.
    pub fn running(tempo: f64, position: f64, num: u16, den: u16) -> HostTransport {
        HostTransport {
            tempo,
            position,
            playing: true,
            signature: Some((num, den)),
        }
    }

    fn apply(&self, i: &mut Instance) {
        i.set_tempo(self.tempo);
        i.set_transport(self.position, self.playing);
        i.set_time_signature(self.signature);
    }
}

/// A note or MIDI message a device sent, at a frame of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SentNote {
    pub frame: usize,
    pub data: [u8; 3],
}

/// The first place two runs' notes out part, said plainly; `None` when they are the same, event for
/// event (frame, status, key, velocity, in order).
pub fn notes_differ(reference: &[SentNote], port: &[SentNote]) -> Option<String> {
    if reference == port {
        return None;
    }
    let at = reference
        .iter()
        .zip(port)
        .position(|(a, b)| a != b)
        .unwrap_or(reference.len().min(port.len()));
    Some(format!(
        "{} notes out in the reference, {} in the port; the first difference at event {at}: \
         reference {:?}, port {:?}",
        reference.len(),
        port.len(),
        reference.get(at),
        port.get(at)
    ))
}

/// A parameter moved to a plain value at a frame of a run.
#[derive(Clone, Debug)]
pub struct Move {
    pub frame: usize,
    pub key: String,
    pub value: f64,
}

/// One case's result.
#[derive(Clone, Debug)]
pub struct Comparison {
    pub case: String,
    /// The peak difference, dBFS.
    pub diff_db: f64,
    /// The reference's output peak: a case whose output is silent proves little, and says so.
    pub peak: f32,
    /// How many notes and MIDI messages the reference sent.
    pub notes: usize,
    /// Where the port's notes out part from the reference's, when they do.
    pub notes_diff: Option<String>,
}

impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{:<48} diff {:>8.1} dBFS   output peak {:.4}",
            self.case, self.diff_db, self.peak
        )?;
        if self.notes > 0 || self.notes_diff.is_some() {
            write!(f, "   notes out {}", self.notes)?;
            if self.notes_diff.is_some() {
                write!(f, " (differ)")?;
            }
        }
        Ok(())
    }
}

/// The same device from the reference and the port, activated alike.
pub struct Pair {
    pub reference: Instance,
    pub port: Instance,
    params: Vec<ParamInfo>,
    /// The transport both report from the first block of each run; none by default.
    pub transport: Option<HostTransport>,
    /// Raw MIDI both are sent in each run, beside its notes.
    pub midi: Vec<Midi>,
}

impl Pair {
    /// Plugin `plugin_id` from both libraries, activated at `rate` with blocks of `block` frames.
    pub fn open(
        reference: &Library,
        port: &Library,
        plugin_id: &str,
        rate: f64,
        block: usize,
    ) -> Pair {
        let mut r = reference
            .create(plugin_id)
            .unwrap_or_else(|e| panic!("the reference has no {plugin_id}: {e}"));
        let mut p = port
            .create(plugin_id)
            .unwrap_or_else(|e| panic!("the port has no {plugin_id}: {e}"));
        r.activate(rate, block as u32);
        p.activate(rate, block as u32);
        let params = r.params();
        Pair {
            reference: r,
            port: p,
            params,
            transport: None,
            midi: Vec::new(),
        }
    }

    /// The reference's parameters (the port's are held equal to them by [`Plan::run`]).
    pub fn params(&self) -> &[ParamInfo] {
        &self.params
    }

    fn id_of(&self, key: &str) -> u32 {
        self.params
            .iter()
            .find(|p| p.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no parameter {key}"))
            .id
    }

    /// Sets parameters between blocks in both, as a host's flush does.
    pub fn set(&mut self, values: &[(&str, f64)]) {
        let ids: Vec<(u32, f64)> = values.iter().map(|(k, v)| (self.id_of(k), *v)).collect();
        self.reference.set_values(&ids);
        self.port.set_values(&ids);
    }

    /// Every parameter to its default, then `values` over it: a sparse factory preset as a host
    /// applies it.
    pub fn apply_over_defaults(&mut self, values: &[(String, f64)]) {
        let mut all: Vec<(u32, f64)> = self.params.iter().map(|p| (p.id, p.default)).collect();
        for (k, v) in values {
            let id = self.id_of(k);
            if let Some(slot) = all.iter_mut().find(|(i, _)| *i == id) {
                slot.1 = *v;
            }
        }
        self.reference.set_values(&all);
        self.port.set_values(&all);
    }

    /// Runs `main` (a channel per entry), each sidechain port's channels, `moves`, `notes` and the
    /// pair's MIDI through both, a block at a time, the transport (when the pair has one) set at
    /// the start; the comparison named `case`, of the audio and of the notes each sent.
    pub fn run(
        &mut self,
        case: &str,
        main: &[Vec<f32>],
        sidechains: &[Vec<Vec<f32>>],
        moves: &[Move],
        notes: &[Note],
    ) -> Comparison {
        let frames = main[0].len();
        let block = BLOCK;
        let moves: Vec<(usize, u32, f64)> = moves
            .iter()
            .map(|m| (m.frame, self.id_of(&m.key), m.value))
            .collect();
        let (mut out_r, mut out_p) = (
            vec![Vec::with_capacity(frames); main.len()],
            vec![Vec::with_capacity(frames); main.len()],
        );
        if let Some(t) = self.transport {
            t.apply(&mut self.reference);
            t.apply(&mut self.port);
        }
        let (mut sent_r, mut sent_p) = (Vec::new(), Vec::new());
        let mut start = 0;
        while start < frames {
            let len = block.min(frames - start);
            let cut = |chs: &[Vec<f32>]| -> Vec<Vec<f32>> {
                chs.iter().map(|c| c[start..start + len].to_vec()).collect()
            };
            let main_b = cut(main);
            let side_b: Vec<Vec<Vec<f32>>> = sidechains.iter().map(|s| cut(s)).collect();
            let params: Vec<ParamEvent> = moves
                .iter()
                .filter(|(f, _, _)| (start..start + len).contains(f))
                .map(|&(f, id, value)| ParamEvent {
                    time: (f - start) as u32,
                    id,
                    value,
                })
                .collect();
            let mut events: Vec<NoteEvent> = Vec::new();
            for n in notes {
                for (frame, on) in [(n.at, true), (n.off, false)] {
                    if (start..start + len).contains(&frame) {
                        events.push(NoteEvent {
                            time: (frame - start) as u32,
                            on,
                            key: n.key,
                            velocity: if on { n.velocity } else { 0.0 },
                        });
                    }
                }
            }
            events.sort_by_key(|e| e.time);
            let midi: Vec<MidiMsg> = self
                .midi
                .iter()
                .filter(|m| (start..start + len).contains(&m.frame))
                .map(|m| MidiMsg {
                    time: (m.frame - start) as u32,
                    data: m.data,
                })
                .collect();
            let input = Input {
                main: &main_b,
                sidechains: &side_b,
                params: &params,
                notes: &events,
                midi: &midi,
            };
            let r = self.reference.run(&input);
            let p = self.port.run(&input);
            for (dst, src) in out_r.iter_mut().zip(&r.main) {
                dst.extend_from_slice(src);
            }
            for (dst, src) in out_p.iter_mut().zip(&p.main) {
                dst.extend_from_slice(src);
            }
            let sent = |e: &OutEvent| SentNote {
                frame: start + e.time as usize,
                data: e.data,
            };
            sent_r.extend(r.notes.iter().map(sent));
            sent_p.extend(p.notes.iter().map(sent));
            start += len;
        }
        Comparison {
            case: case.to_owned(),
            diff_db: peak_diff_db(&out_r, &out_p),
            peak: peak(&out_r),
            notes: sent_r.len(),
            notes_diff: notes_differ(&sent_r, &sent_p),
        }
    }

    /// Forgets what both heard (a deactivate and an activate, which clears every device's memory;
    /// the host's `reset` does not, in the C++ bundle).
    pub fn restart(&mut self, rate: f64) {
        for i in [&mut self.reference, &mut self.port] {
            i.deactivate();
            i.activate(rate, BLOCK as u32);
        }
    }
}

/// How a run moves parameters inside blocks.
#[derive(Clone, Debug, Default)]
pub enum Automation {
    /// Every parameter in turn to a quarter and to three quarters of its range, on frames that fall
    /// inside blocks, then back to its default.
    #[default]
    Generated,
    Explicit(Vec<Move>),
    None,
}

/// What a device's port is held to: the standard cases of the definition of done, with its floor.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The registry id (the CLAP id is the SDK's prefix and this).
    pub device: &'static str,
    pub plugin_id: String,
    /// The worst peak difference allowed, dBFS (class A: -90).
    pub floor_db: f64,
    /// The length of each signal case, frames.
    pub frames: usize,
    /// Notes to play in every case: an instrument's, or a note effect's.
    pub notes: Vec<Note>,
    pub automation: Automation,
    /// Whether the input signals matter (false for an instrument, which ignores its input).
    pub audio_input: bool,
    /// The transport the host reports in every case (a tempo-synced device's grid); none by
    /// default.
    pub transport: Option<HostTransport>,
    /// Raw MIDI sent in every case beside the notes (a controller to pass through, a panic).
    pub midi: Vec<Midi>,
    /// Whether every case feeds every sidechain port noise of its own (the vocoder's modulator:
    /// without it the device is silent, and a silent case proves nothing).
    pub sidechain_input: bool,
    /// Factory presets the reference plays as silence by design (the vocoder's Held Vowel freezes
    /// envelopes that never opened): the port is held to silence there too, instead of the case
    /// failing for proving nothing.
    pub silent_presets: &'static [&'static str],
}

impl Plan {
    /// The standard plan for `device`: four signals of 0.5 s, generated automation, no notes.
    pub fn new(device: &'static str, plugin_id: String) -> Plan {
        Plan {
            device,
            plugin_id,
            floor_db: -90.0,
            frames: 24_000,
            notes: Vec::new(),
            automation: Automation::Generated,
            transport: None,
            midi: Vec::new(),
            audio_input: true,
            sidechain_input: false,
            silent_presets: &[],
        }
    }

    /// A chord held, released, and a note struck again: what an instrument plays in every case.
    pub fn chord(frames: usize) -> Vec<Note> {
        let mut notes: Vec<Note> = [60i16, 64, 67]
            .iter()
            .enumerate()
            .map(|(i, &key)| Note {
                at: 100 + i * 37,
                off: frames / 2,
                key,
                velocity: 0.8 - 0.1 * i as f64,
            })
            .collect();
        notes.push(Note {
            at: frames * 5 / 8,
            off: frames * 7 / 8,
            key: 48,
            velocity: 1.0,
        });
        notes
    }

    fn moves(&self, params: &[ParamInfo]) -> Vec<Move> {
        match &self.automation {
            Automation::None => Vec::new(),
            Automation::Explicit(m) => m.clone(),
            Automation::Generated => {
                let step = (self.frames / (params.len() * 3 + 1)).max(1);
                let mut frame = BLOCK / 3;
                let mut moves = Vec::new();
                for p in params {
                    let Some(key) = p.key.clone() else { continue };
                    let stepped = p.flags & zonus_clap_sys::CLAP_PARAM_IS_STEPPED != 0;
                    for f in [0.25, 0.75] {
                        let mut v = p.min + f * (p.max - p.min);
                        if stepped {
                            v = v.round();
                        }
                        moves.push(Move {
                            frame,
                            key: key.clone(),
                            value: v,
                        });
                        frame += step;
                    }
                    moves.push(Move {
                        frame,
                        key,
                        value: p.default,
                    });
                    frame += step;
                }
                moves.retain(|m| m.frame < self.frames);
                moves
            }
        }
    }

    /// Which parameters' moves alone take a run above the floor: each key's moves on their own.
    fn culprits(
        &self,
        pair: &mut Pair,
        report: &mut Report,
        signal: &str,
        input: &[Vec<f32>],
        quiet: &[Vec<Vec<f32>>],
        moves: &[Move],
    ) {
        let mut keys: Vec<&str> = moves.iter().map(|m| m.key.as_str()).collect();
        keys.dedup();
        let mut found = 0;
        for key in keys {
            let own: Vec<Move> = moves.iter().filter(|m| m.key == key).cloned().collect();
            pair.restart(RATE);
            let c = pair.run(
                &format!("{signal}, {key} alone"),
                input,
                quiet,
                &own,
                &self.notes,
            );
            if c.diff_db > self.floor_db || c.notes_diff.is_some() {
                println!("  {}:   culprit: {c}", self.device);
                report
                    .failures
                    .push(format!("{c}: one parameter's moves alone"));
                found += 1;
            }
        }
        if found == 0 {
            println!(
                "  {}:   no parameter alone: an interaction of several",
                self.device
            );
        }
    }

    /// The pair this plan runs: both instances at the standard rate and block, with the plan's
    /// transport and MIDI.
    pub fn open(&self, reference: &Library, port: &Library) -> Pair {
        let mut pair = Pair::open(reference, port, &self.plugin_id, RATE, BLOCK);
        pair.transport = self.transport;
        pair.midi = self.midi.clone();
        pair
    }

    /// Every standard case against both libraries; a report to print and to hold to the floor.
    pub fn run(&self, reference: &Library, port: &Library) -> Report {
        let mut report = Report::new(self.device, self.floor_db);
        let allocations = port.rt_violations();
        let mut pair = self.open(reference, port);
        report.identity(&pair);
        let provider = format!("{}.presets", self.plugin_id);
        report.discovery(reference.discover(&provider), port.discover(&provider));
        report.check(
            "tag vocabulary",
            reference.tag_vocabulary(),
            port.tag_vocabulary(),
        );

        let channels = pair
            .reference
            .audio_ports(true)
            .first()
            .map_or(2, |p| p.channels as usize);
        let sidechains: Vec<usize> = pair
            .reference
            .audio_ports(true)
            .iter()
            .skip(1)
            .map(|p| p.channels as usize)
            .collect();
        let n = self.frames;
        let signals: Vec<(&str, Vec<Vec<f32>>)> = vec![
            (
                "noise",
                (0..channels).map(|c| noise(1 + c as u64, n)).collect(),
            ),
            ("sweep", (0..channels).map(|_| sweep(n, RATE)).collect()),
            ("impulse", (0..channels).map(|_| impulse(n)).collect()),
            ("silence", vec![vec![0.0; n]; channels]),
        ];
        let quiet: Vec<Vec<Vec<f32>>> = sidechains
            .iter()
            .enumerate()
            .map(|(i, &w)| {
                if self.sidechain_input {
                    (0..w).map(|c| noise(200 + (i * 8 + c) as u64, n)).collect()
                } else {
                    vec![vec![0.0; n]; w]
                }
            })
            .collect();
        let signals = if self.audio_input {
            &signals[..]
        } else {
            &signals[3..]
        };

        for (name, input) in signals {
            pair.restart(RATE);
            report.add(pair.run(
                &format!("{name}, defaults"),
                input,
                &quiet,
                &[],
                &self.notes,
            ));
        }
        let moves = self.moves(pair.params());
        if !moves.is_empty() {
            for (name, input) in signals {
                pair.restart(RATE);
                let c = pair.run(
                    &format!("{name}, {} parameter moves", moves.len()),
                    input,
                    &quiet,
                    &moves,
                    &self.notes,
                );
                let above = c.diff_db > self.floor_db || c.notes_diff.is_some();
                report.add(c);
                if above {
                    self.culprits(&mut pair, &mut report, name, input, &quiet, &moves);
                }
            }
        }
        // Every sidechain fed its own noise, under noise on the main bus.
        for s in 0..sidechains.len() {
            let feeds: Vec<Vec<Vec<f32>>> = sidechains
                .iter()
                .enumerate()
                .map(|(i, &w)| {
                    if i == s {
                        (0..w).map(|c| noise(100 + c as u64, n)).collect()
                    } else {
                        vec![vec![0.0; n]; w]
                    }
                })
                .collect();
            pair.restart(RATE);
            report.add(pair.run(
                &format!("sidechain {} fed", s + 1),
                &signals[0].1,
                &feeds,
                &moves,
                &self.notes,
            ));
        }
        // Every factory preset of the reference, over the defaults.
        // The sound of a preset is its name and values; its tags may be refiled by the port (FM
        // Six's were), which is reported, not failed.
        let presets = pair.reference.factory_presets();
        let ported = pair.port.factory_presets();
        let sound = |p: &crate::PresetInfo| (p.name.clone(), p.values.clone());
        if ported.len() < presets.len()
            || presets
                .iter()
                .zip(&ported)
                .any(|(a, b)| sound(a) != sound(b))
        {
            report.fail(format!(
                "the port's factory presets do not begin with the reference's {} (it lists {})",
                presets.len(),
                ported.len()
            ));
        }
        let retagged = presets
            .iter()
            .zip(&ported)
            .filter(|(a, b)| a.tags != b.tags)
            .count();
        println!(
            "  {}: {} factory presets ({} more in the port), {retagged} refiled under other tags",
            self.device,
            presets.len(),
            ported.len().saturating_sub(presets.len())
        );
        for preset in &presets {
            // On a fresh device, as a host loads a preset onto one: each parameter's first write
            // since the device was made lands whatever it is, where a later one within
            // `approximatelyEqual` of the value held does not (the delay's 300 ms on a fresh
            // device, a sample's fraction apart, was missed after the automated cases).
            let mut fresh = self.open(reference, port);
            fresh.apply_over_defaults(&preset.values);
            let c = fresh.run(
                &format!("preset {}", preset.name),
                &signals[0].1,
                &quiet,
                &[],
                &self.notes,
            );
            if self.silent_presets.contains(&preset.name.as_str()) {
                if c.peak >= 1e-4 || c.diff_db > -200.0 {
                    report.fail(format!(
                        "{c}: silent by design in the reference, not in the port"
                    ));
                }
            } else if c.peak < 1e-4 {
                report.fail(format!(
                    "{c}: the reference is silent, which proves nothing"
                ));
            }
            report.add(c);
        }
        pair.apply_over_defaults(&[]);
        report.state(&mut pair, &moves);
        match (allocations, port.rt_violations()) {
            (Some(before), Some(after)) if after != before => report.fail(format!(
                "{} allocation(s) inside process (the SDK's rt_guard)",
                after - before
            )),
            (Some(_), Some(_)) => println!("  {}: no allocation inside process", self.device),
            _ => println!(
                "  {}: allocations not counted (a library built without the rt-guard feature)",
                self.device
            ),
        }
        report
    }
}

/// What a plan found.
pub struct Report {
    device: &'static str,
    floor_db: f64,
    pub comparisons: Vec<Comparison>,
    pub failures: Vec<String>,
}

impl Report {
    fn new(device: &'static str, floor_db: f64) -> Report {
        Report {
            device,
            floor_db,
            comparisons: Vec::new(),
            failures: Vec::new(),
        }
    }

    /// Adds a case's result; above the floor it is a failure too.
    pub fn add(&mut self, c: Comparison) {
        println!("  {}: {c}", self.device);
        if !(c.diff_db <= self.floor_db || c.diff_db == f64::NEG_INFINITY) {
            self.failures
                .push(format!("{c} is above the floor of {} dBFS", self.floor_db));
        }
        if let Some(d) = &c.notes_diff {
            self.failures
                .push(format!("{c}: the notes out differ: {d}"));
        }
        self.comparisons.push(c);
    }

    pub fn fail(&mut self, what: String) {
        println!("  {}: FAIL {what}", self.device);
        self.failures.push(what);
    }

    fn check<T: PartialEq + fmt::Debug>(&mut self, what: &str, reference: T, port: T) {
        if reference == port {
            let shown = format!("{port:?}");
            if shown.len() <= 160 {
                println!("  {}: {what}: {shown}", self.device);
            } else {
                println!("  {}: {what}: identical", self.device);
            }
        } else {
            self.fail(format!("{what}: reference {reference:?}, port {port:?}"));
        }
    }

    /// The same plugin to a host: parameters (id, key, name, range, default, flags), the registry
    /// id, ports, latency and tail.
    fn identity(&mut self, pair: &Pair) {
        let (r, p) = (&pair.reference, &pair.port);
        // A parameter only the port has is appended after the reference's (the plan's rule for
        // Rust-only parameters, `DeviceContractRust.inc`); nothing of the reference's moves.
        let (rp, pp) = (r.params(), p.params());
        let differing: Vec<_> = rp.iter().zip(&pp).filter(|(a, b)| a != b).collect();
        if differing.is_empty() && pp.len() >= rp.len() {
            println!(
                "  {}: {} parameters identical, {} appended by the port",
                self.device,
                rp.len(),
                pp.len() - rp.len()
            );
        } else {
            for (a, b) in differing {
                self.fail(format!("parameter: reference {a:?}, port {b:?}"));
            }
            if pp.len() < rp.len() {
                self.fail(format!(
                    "{} parameters in the reference, {} in the port",
                    rp.len(),
                    pp.len()
                ));
            }
        }
        self.check("persistent id", r.persistent_id(), p.persistent_id());
        self.check("input ports", r.audio_ports(true), p.audio_ports(true));
        self.check("output ports", r.audio_ports(false), p.audio_ports(false));
        self.check(
            "note ports (in, out)",
            (r.note_ports(true), r.note_ports(false)),
            (p.note_ports(true), p.note_ports(false)),
        );
        self.check("latency", r.latency(), p.latency());
        self.check("tail", r.tail(), p.tail());
        self.check(
            "reports gain reduction",
            r.gain_reduction_db().is_some(),
            p.gain_reduction_db().is_some(),
        );
        // A mini view's pixels are another renderer's: what is
        // held here is that there is one, whether it is live, and that it draws.
        self.check(
            "mini view (has, live)",
            (r.mini_view_has(), r.mini_view_is_live()),
            (p.mini_view_has(), p.mini_view_is_live()),
        );
        if p.mini_view_has() && p.mini_view_render(120, 80, 0xff18191d).is_none() {
            self.fail("the port's mini view draws nothing at 120 x 80".into());
        }
    }

    /// The same provider, locations and file type; the port's presets begin with the reference's
    /// (a port's own bank may add to it, as FM Six's does).
    fn discovery(&mut self, r: Option<crate::Provider>, p: Option<crate::Provider>) {
        let (has_r, has_p) = (r.is_some(), p.is_some());
        let (Some(mut r), Some(mut p)) = (r, p) else {
            self.check("preset discovery provider exists", has_r, has_p);
            return;
        };
        // The factory content only: the user's folder is shared by both libraries and by whatever
        // else runs beside this (a test saving a user preset), so its content is not this check's;
        // its location is, compared with the provider. Tags (features) may be refiled by the port,
        // as for the factory presets.
        let untagged = |v: Vec<crate::DiscoveredPreset>| -> Vec<crate::DiscoveredPreset> {
            v.into_iter()
                .filter(|p| p.flags & zonus_clap_sys::CLAP_PRESET_DISCOVERY_IS_FACTORY_CONTENT != 0)
                .map(|p| crate::DiscoveredPreset {
                    features: Vec::new(),
                    ..p
                })
                .collect()
        };
        let (rp, pp) = (
            untagged(std::mem::take(&mut r.presets)),
            untagged(std::mem::take(&mut p.presets)),
        );
        self.check("preset discovery provider", r, p);
        if pp.len() >= rp.len() && pp[..rp.len()] == rp[..] {
            println!(
                "  {}: discovered presets: the reference's {} first, {} more",
                self.device,
                rp.len(),
                pp.len() - rp.len()
            );
        } else {
            let first = rp.iter().zip(&pp).find(|(a, b)| a != b);
            self.fail(format!(
                "discovered presets: {} in the reference, {} in the port; first difference {first:?}",
                rp.len(),
                pp.len()
            ));
        }
    }

    /// A state written by either loads in the other with every value, after the automation left
    /// the parameters away from their defaults.
    fn state(&mut self, pair: &mut Pair, moves: &[Move]) {
        let mut values: Vec<(&str, f64)> = Vec::new();
        for m in moves
            .iter()
            .filter(|m| m.value != default_of(pair.params(), &m.key))
        {
            values.retain(|(k, _)| *k != m.key);
            values.push((&m.key, m.value));
        }
        let values: Vec<(String, f64)> =
            values.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        let set: Vec<(&str, f64)> = values.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        pair.set(&set);
        let ids: Vec<u32> = pair.params().iter().map(|p| p.id).collect();
        let read =
            |i: &Instance| -> Vec<Option<f64>> { ids.iter().map(|id| i.value(*id)).collect() };
        let written_r = pair.reference.save_state();
        let written_p = pair.port.save_state();
        let (before_r, before_p) = (read(&pair.reference), read(&pair.port));
        pair.apply_over_defaults(&[]);
        pair.port.load_state(&written_r);
        pair.reference.load_state(&written_p);
        let (after_p, after_r) = (read(&pair.port), read(&pair.reference));
        self.check(
            &format!(
                "reference state ({} values moved) read by the port",
                values.len()
            ),
            before_r,
            after_p,
        );
        self.check("port state read by the reference", before_p, after_r);
    }

    /// Fails the test with every failure listed, when there is one.
    pub fn assert_passed(&self) {
        assert!(
            self.failures.is_empty(),
            "{}: {} failure(s):\n  {}",
            self.device,
            self.failures.len(),
            self.failures.join("\n  ")
        );
    }
}

fn default_of(params: &[ParamInfo], key: &str) -> f64 {
    params
        .iter()
        .find(|p| p.key.as_deref() == Some(key))
        .map_or(f64::NAN, |p| p.default)
}

//! What the port plan's foundation added to the plugin layer (v0.7.0), through the testkit's host:
//! sidechain inputs, gain reduction, tail, a latency that changes while active, note output, a
//! configurable main bus, state beyond the parameters with a migration, and no allocation in
//! `process`.

use zonus_device_sdk::{
    Block, DeviceDef, EditorContext, MidiEvent, MiniView, ParamSpec, Processor, State,
};
use zonus_device_testkit::{Input, Instance, Library, NoteEvent, OutEvent, ParamEvent};

const RATE: f64 = 48_000.0;

struct Features {
    latency: u32,
}

impl Processor for Features {
    fn process(&mut self, block: &mut Block, params: &[f64]) {
        let listen = params[0] > 0.5;
        self.latency = params[2] as u32;
        // The main bus plus sidechain 1, so a test sees what arrived on each.
        for c in 0..block.channels() {
            let side: [f32; 4096] = {
                let mut s = [0.0; 4096];
                if let Some(sc) = block.sidechain(0, c) {
                    s[..sc.len()].copy_from_slice(sc);
                }
                s
            };
            for (x, s) in block.channel_mut(c).iter_mut().zip(side) {
                *x += s;
            }
        }
        block.set_gain_reduction_db(if listen { -6.0 } else { 0.0 });
        block.set_meter(1, 0.25);
        let notes: [Option<MidiEvent>; 16] = {
            let mut n = [None; 16];
            for (slot, e) in n.iter_mut().zip(block.midi()) {
                *slot = Some(*e);
            }
            n
        };
        for e in notes.into_iter().flatten() {
            if e.is_note_on() || e.is_note_off() {
                let mut up = e;
                up.data[1] += 12;
                block.send_midi(up);
            }
        }
    }

    fn latency(&self) -> u32 {
        self.latency
    }
}

static PARAMS: [ParamSpec; 4] = [
    ParamSpec::bool("listen", "Listen", false),
    ParamSpec::float("tail", "Tail", 0.0, 10.0, 0.5),
    ParamSpec::int("latency", "Latency", 0, 1000, 0),
    // An editor's setting, saved but never automated (the surround panner's Link).
    ParamSpec::choice("link", "Link", &["Off", "Link"], 0).not_automatable(),
];

fn listens(params: &[f64], input: usize) -> bool {
    input == 0 && params[0] > 0.5
}

pub static DEF: DeviceDef = DeviceDef {
    id: "testfeatures",
    name: "Test Features",
    category: "Dynamics",
    features: &["audio-effect", "stereo"],
    params: &PARAMS,
    create: || Box::new(Features { latency: 0 }),
    midi_in: true,
    midi_out: true,
    sidechains: &["Sidechain 1", "Sidechain 2"],
    sidechain_in_use: Some(listens),
    gain_reduction: true,
    tail: Some(|p| p[1]),
    meter_slots: 2,
    mini_view: Some(|| Box::new(Mini { renders: 0 })),
    ..DeviceDef::DEFAULTS
};

/// A mini view whose left part is lit while the device listens, and whose right edge is a handle
/// that drags the tail: 0 s at the bottom, 10 s at the top.
struct Mini {
    renders: u32,
}

thread_local! {
    /// The host's theme as the mini view's context last saw it: (revision, file).
    static SEEN_THEME: std::cell::RefCell<Option<(u64, String)>> = const { std::cell::RefCell::new(None) };
}

impl MiniView for Mini {
    fn is_live(&self) -> bool {
        true
    }

    fn render(
        &mut self,
        context: &EditorContext,
        pixels: &mut [u8],
        width: u32,
        height: u32,
        stride: usize,
        background_argb: u32,
    ) -> bool {
        self.renders += 1;
        SEEN_THEME.set(context.host_theme_revision().zip(context.host_theme()));
        let listen = context.value(0) > 0.5;
        let bg = background_argb.to_le_bytes(); // B, G, R, A in memory order
        for y in 0..height as usize {
            for x in 0..width as usize {
                let px = &mut pixels[y * stride + x * 4..][..4];
                let lit = listen && x < width as usize / 2;
                px.copy_from_slice(if lit { &[0, 0, 255, 255] } else { &bg });
            }
        }
        true
    }

    fn handle_at(&mut self, _: &EditorContext, width: u32, _: u32, x: i32, _: i32) -> Option<i32> {
        (x >= width as i32 - 4).then_some(7)
    }

    fn drag_to(
        &mut self,
        _: &EditorContext,
        handle: i32,
        _: u32,
        height: u32,
        _: i32,
        y: i32,
    ) -> Vec<(&'static str, f64)> {
        if handle != 7 {
            return Vec::new();
        }
        let up = 1.0 - (y as f64 / f64::from(height)).clamp(0.0, 1.0);
        vec![("tail", 10.0 * up), ("listen", 1.0)]
    }
}

fn library() -> Library {
    Library::from_entry(&crate::clap_entry).unwrap()
}

fn open(lib: &Library) -> Instance {
    let mut i = lib
        .create(&zonus_device_sdk::plugin_id("testfeatures"))
        .unwrap();
    i.activate(RATE, 512);
    i
}

fn id(key: &str) -> u32 {
    zonus_device_sdk::param_id(key)
}

#[test]
fn sidechains_are_input_ports_after_the_main_one_and_say_whether_they_are_heard() {
    let lib = library();
    let mut i = lib
        .create(&zonus_device_sdk::plugin_id("testfeatures"))
        .unwrap();
    let ins: Vec<(String, u32, u32)> = i
        .audio_ports(true)
        .into_iter()
        .map(|p| (p.name, p.channels, p.in_place_pair))
        .collect();
    println!("inputs {ins:?}");
    assert_eq!(
        ins,
        [
            ("Input".to_owned(), 2, 0),
            ("Sidechain 1".to_owned(), 2, u32::MAX),
            ("Sidechain 2".to_owned(), 2, u32::MAX)
        ]
    );
    assert_eq!(i.audio_ports(false).len(), 1);
    assert_eq!((i.note_ports(true), i.note_ports(false)), (1, 1));

    // Mono or stereo only, for a device that is not any-width.
    assert!(i.configure_main(1), "mono is taken");
    assert_eq!(i.audio_ports(true)[0].channels, 1);
    assert!(!i.configure_main(3), "three channels are refused");
    assert!(i.configure_main(2));

    i.activate(RATE, 512);
    assert!(!i.configure_main(1), "not while active");
    let main = vec![vec![0.5f32; 64]; 2];
    let side = vec![vec![vec![0.25f32; 64]; 2], vec![vec![9.0f32; 64]; 2]];
    let out = i.run(&Input {
        main: &main,
        sidechains: &side,
        ..Input::default()
    });
    println!("main 0.5 + sidechain 1 0.25 -> {}", out.main[0][10]);
    assert_eq!(
        out.main[0][10], 0.75,
        "sidechain 1 arrived, sidechain 2 did not leak in"
    );

    assert!(!i.sidechain_in_use(1), "not listening at the default");
    assert_eq!(i.gain_reduction_db(), Some(0.0));
    i.set_values(&[(id("listen"), 1.0)]);
    i.process(&main, &[]);
    println!(
        "in use: main {}, sc1 {}, sc2 {}; gain reduction {:?}",
        i.sidechain_in_use(0),
        i.sidechain_in_use(1),
        i.sidechain_in_use(2),
        i.gain_reduction_db()
    );
    assert!(!i.sidechain_in_use(0) && i.sidechain_in_use(1) && !i.sidechain_in_use(2));
    assert_eq!(i.gain_reduction_db(), Some(-6.0));
}

#[test]
fn a_setting_that_is_never_automated_tells_the_host_so() {
    let lib = library();
    let i = open(&lib);
    let automatable: Vec<(String, bool)> = i
        .params()
        .into_iter()
        .map(|p| {
            (
                p.key.unwrap_or_default(),
                p.flags & zonus_clap_sys::CLAP_PARAM_IS_AUTOMATABLE != 0,
            )
        })
        .collect();
    println!("automatable: {automatable:?}");
    assert_eq!(
        automatable,
        [
            ("listen".to_owned(), true),
            ("tail".to_owned(), true),
            ("latency".to_owned(), true),
            ("link".to_owned(), false),
        ]
    );
}

#[test]
fn the_tail_follows_the_values_in_samples() {
    let lib = library();
    let mut i = open(&lib);
    println!("default tail {:?}", i.tail());
    assert_eq!(i.tail(), Some(24_000), "0.5 s at 48 kHz");
    let main = vec![vec![0.0f32; 64]; 2];
    i.process(
        &main,
        &[ParamEvent {
            time: 10,
            id: id("tail"),
            value: 2.0,
        }],
    );
    println!("after a block moving it to 2 s: {:?}", i.tail());
    assert_eq!(i.tail(), Some(96_000));
}

#[test]
fn a_latency_that_moves_while_active_asks_the_host_for_a_restart() {
    let lib = library();
    let mut i = open(&lib);
    assert_eq!(i.latency(), 0);
    let main = vec![vec![0.0f32; 64]; 2];
    i.process(
        &main,
        &[ParamEvent {
            time: 0,
            id: id("latency"),
            value: 128.0,
        }],
    );
    let ran = i.idle();
    println!(
        "latency {} after the block; callback ran {ran}; host calls {:?}",
        i.latency(),
        i.host_calls()
    );
    assert!(ran, "the device asked for the main thread");
    assert_eq!(i.latency(), 128);
    assert_eq!(
        i.host_calls().restarts,
        1,
        "active: a restart, not latency.changed"
    );
    assert_eq!(i.host_calls().latency_changed, 0);
    i.deactivate();
    i.activate(RATE, 512);
    assert_eq!(i.latency(), 128, "the new figure from the next activate");
    assert!(!i.idle(), "nothing more to say");
}

#[test]
fn every_blocks_notes_out_reach_the_test_host_not_only_the_firsts() {
    // The test host's output list once lost its room after the first block, and every later note
    // was dropped unseen.
    let lib = library();
    let mut i = open(&lib);
    let main = vec![vec![0.0f32; 128]; 2];
    for block in 0..4 {
        let key = 60 + block;
        let out = i.run(&Input {
            main: &main,
            notes: &[NoteEvent {
                time: 7,
                on: true,
                key,
                velocity: 1.0,
            }],
            ..Input::default()
        });
        assert_eq!(
            out.notes,
            [OutEvent {
                time: 7,
                data: [0x90, key as u8 + 12, 127]
            }],
            "block {block}"
        );
    }
}

#[test]
fn the_device_plays_notes_out_at_their_frames() {
    let lib = library();
    let mut i = open(&lib);
    let main = vec![vec![0.0f32; 128]; 2];
    let out = i.run(&Input {
        main: &main,
        notes: &[
            NoteEvent {
                time: 5,
                on: true,
                key: 60,
                velocity: 1.0,
            },
            NoteEvent {
                time: 90,
                on: false,
                key: 60,
                velocity: 0.0,
            },
        ],
        ..Input::default()
    });
    println!("notes out {:?}", out.notes);
    assert_eq!(
        out.notes,
        [
            OutEvent {
                time: 5,
                data: [0x90, 72, 127]
            },
            OutEvent {
                time: 90,
                data: [0x80, 72, 0]
            }
        ]
    );
}

#[test]
fn a_loaded_state_sets_the_values_and_tells_the_host() {
    let mut state = State::new("testfeatures");
    state.parameters.insert("listen".into(), 1.0);
    state.parameters.insert("tail".into(), 3.5);
    state.extra.insert("compact".into(), true.into());
    let lib = library();
    let mut i = open(&lib);
    assert!(i.load_state(&state.to_bytes()));
    assert_eq!(i.value(id("tail")), Some(3.5));
    assert_eq!(i.value(id("listen")), Some(1.0));
    assert!(
        i.host_calls().rescans >= 1,
        "the host is told the values changed"
    );
    let saved = State::from_bytes(&i.save_state()).unwrap();
    assert_eq!(saved.extra, state.extra, "carried through");
}

#[test]
fn process_allocates_nothing() {
    let lib = library();
    let mut i = open(&lib);
    let main = vec![vec![0.1f32; 512]; 2];
    let side = vec![vec![vec![0.1f32; 512]; 2]; 2];
    let notes = [NoteEvent {
        time: 3,
        on: true,
        key: 64,
        velocity: 0.5,
    }];
    let params = [ParamEvent {
        time: 100,
        id: id("latency"),
        value: 7.0,
    }];
    let input = Input {
        main: &main,
        sidechains: &side,
        params: &params,
        notes: &notes,
        midi: &[],
    };
    i.run(&input); // the first block may set up what the host's lists need
    let before = zonus_device_sdk::rt_guard::thread_violations();
    for _ in 0..8 {
        i.run(&input);
    }
    let after = zonus_device_sdk::rt_guard::thread_violations();
    println!(
        "allocations inside process on this thread: {}",
        after - before
    );
    assert_eq!(after, before);
}

struct Allocates;

impl Processor for Allocates {
    fn process(&mut self, block: &mut Block, _: &[f64]) {
        let copy: Vec<f32> = block.channel_mut(0).to_vec();
        std::hint::black_box(copy);
    }
}

pub static ALLOC_DEF: DeviceDef = DeviceDef {
    id: "testallocates",
    name: "Test Allocates",
    category: "Utility",
    create: || Box::new(Allocates),
    ..DeviceDef::DEFAULTS
};

#[test]
fn the_guard_counts_an_allocation_inside_process() {
    let lib = library();
    let mut i = lib
        .create(&zonus_device_sdk::plugin_id("testallocates"))
        .unwrap();
    i.activate(RATE, 512);
    let main = vec![vec![0.1f32; 64]; 2];
    let before = zonus_device_sdk::rt_guard::thread_violations();
    i.process(&main, &[]);
    let after = zonus_device_sdk::rt_guard::thread_violations();
    println!(
        "a Vec made in process: {} counted (an allocation and a free)",
        after - before
    );
    assert_eq!(after - before, 2);
}

#[test]
fn the_mini_view_draws_into_the_hosts_pixels_and_its_handle_drags_the_values_it_names() {
    let lib = library();
    let mut i = open(&lib);
    assert!(i.mini_view_has() && i.mini_view_is_live());
    let bg = 0xff10_2030;
    let off = i.mini_view_render(8, 2, bg).expect("it draws");
    println!("not listening, first pixel {:?} (B, G, R, A)", &off[..4]);
    assert_eq!(
        &off[..4],
        &[0x30, 0x20, 0x10, 0xff],
        "the background, B G R A"
    );
    i.set_values(&[(id("listen"), 1.0)]);
    let on = i.mini_view_render(8, 2, bg).expect("it draws");
    println!(
        "listening, left {:?}, right {:?}",
        &on[..4],
        &on[7 * 4..8 * 4]
    );
    assert_eq!(
        &on[..4],
        &[0, 0, 255, 255],
        "it reads the values the host set"
    );
    assert_eq!(&on[7 * 4..8 * 4], &[0x30, 0x20, 0x10, 0xff]);

    let (handle, none) = (
        i.mini_view_handle_at(60, 40, 58, 10),
        i.mini_view_handle_at(60, 40, 10, 10),
    );
    let drag = i.mini_view_drag_to(handle, 60, 40, 58, 10);
    println!(
        "handle at the right edge {handle}, in the middle {none}; dragged to y 10 of 40: {drag:?}"
    );
    assert_eq!((handle, none), (7, -1));
    assert_eq!(drag, [("tail".to_owned(), 7.5), ("listen".to_owned(), 1.0)]);
    assert_eq!(
        i.value(id("tail")),
        Some(0.5),
        "the device does not apply a drag: the host does"
    );
    assert!(
        i.mini_view_drag_to(3, 60, 40, 0, 0).is_empty(),
        "an unknown handle sets nothing"
    );
}

#[test]
fn the_hosts_theme_reaches_the_device_and_a_change_moves_its_revision() {
    let lib = library();
    let id = zonus_device_sdk::plugin_id("testfeatures");
    // Another host: no theme, the editor wears its own.
    let mut plain = lib.create(&id).unwrap();
    plain.activate(RATE, 512);
    plain.mini_view_render(4, 4, 0xff00_0000);
    assert_eq!(SEEN_THEME.take(), None, "a host without theme/1 gives none");
    assert!(!plain.set_host_theme("{}"));

    let mut zonus = lib.create_with_theme(&id, r#"{"name":"Dark"}"#).unwrap();
    zonus.activate(RATE, 512);
    zonus.mini_view_render(4, 4, 0xff00_0000);
    let first = SEEN_THEME.take().expect("Zonus gives its theme");
    assert!(zonus.set_host_theme(r#"{"name":"Light"}"#));
    zonus.mini_view_render(4, 4, 0xff00_0000);
    let second = SEEN_THEME.take().expect("still");
    println!("first {first:?}, after the change {second:?}");
    assert_eq!(first.1, r#"{"name":"Dark"}"#);
    assert_eq!(second.1, r#"{"name":"Light"}"#);
    assert!(
        second.0 > first.0,
        "the revision moved: the host's and the change announced"
    );
}

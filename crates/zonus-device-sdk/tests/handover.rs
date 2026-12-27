//! State beyond the parameters, on to the audio thread: the device prepares what its processor
//! needs of the state on the main thread (`DeviceDef::prepare`), and the processor receives the
//! newest object at the next block (`Processor::receive`), with nothing allocated or freed on the
//! audio thread. Driven through the testkit's host, as the other feature tests are. Each test
//! prints what it compares.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::ThreadId;

use zonus_device_sdk::{Block, DeviceDef, EditorContext, Processor, State};
use zonus_device_testkit::Instance;

use super::state_nodes::{KEEP, editor, impulse, instance, library, seq_of};

const RATE: f64 = 48_000.0;
const MAX: u32 = 256;

/// An impulse as the IR player would keep one: a number to tell it by, and samples so freeing it
/// is a real free.
struct Impulse {
    seq: u64,
    _samples: Vec<f32>,
}

thread_local! {
    /// Every `prepare` on this thread: (thread, rate, largest block, the impulse's number).
    static PREPARES: RefCell<Vec<(ThreadId, f64, u32, u64)>> = const { RefCell::new(Vec::new()) };
    /// The impulses freed on this thread, by number, in order.
    static DROPPED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// How often `receive` ran on this thread.
    static RECEIVES: Cell<u32> = const { Cell::new(0) };
}

impl Drop for Impulse {
    fn drop(&mut self) {
        DROPPED.with_borrow_mut(|d| d.push(self.seq));
    }
}

fn prepare(state: &State, rate: f64, max_frames: u32) -> Option<Box<dyn Any + Send>> {
    let seq = seq_of(state)?;
    PREPARES.with_borrow_mut(|p| p.push((std::thread::current().id(), rate, max_frames, seq)));
    Some(Box::new(Impulse {
        seq,
        _samples: vec![0.5; 1024],
    }))
}

/// Plays the number of the impulse it holds as its output, so a block says which one it used.
struct Player {
    current: Option<Box<Impulse>>,
}

impl Processor for Player {
    fn receive(&mut self, prepared: Box<dyn Any + Send>) -> Option<Box<dyn Any + Send>> {
        RECEIVES.set(RECEIVES.get() + 1);
        match prepared.downcast::<Impulse>() {
            Ok(new) => self
                .current
                .replace(new)
                .map(|old| old as Box<dyn Any + Send>),
            Err(other) => Some(other),
        }
    }

    fn process(&mut self, block: &mut Block, _: &[f64]) {
        let seq = self.current.as_ref().map_or(0.0, |i| i.seq as f32);
        block.channel_mut(0).fill(seq);
    }
}

pub static DEF: DeviceDef = DeviceDef {
    id: "testhandover",
    name: "Test Handover",
    category: "Utility",
    features: &["audio-effect", "stereo"],
    create: || Box::new(Player { current: None }),
    editor: Some(&KEEP),
    prepare: Some(prepare),
    ..DeviceDef::DEFAULTS
};

/// The number the device played in one block.
fn played(i: &mut Instance) -> f32 {
    i.process(&[vec![0.0; 64], vec![0.0; 64]], &[])[0][0]
}

fn prepared_seqs() -> Vec<u64> {
    PREPARES.with_borrow(|p| p.iter().map(|x| x.3).collect())
}

fn dropped() -> Vec<u64> {
    DROPPED.with_borrow(|d| d.clone())
}

fn blob_with(seq: u64) -> Vec<u8> {
    let mut s = State::new("testhandover");
    s.extra.insert("impulse".into(), impulse(seq));
    s.to_bytes()
}

#[test]
fn prepare_runs_on_the_main_thread_at_activate_after_a_load_and_after_an_edit() {
    let lib = library();
    let mut i = instance(&lib, "testhandover");
    assert!(i.load_state(&blob_with(1)));
    println!("prepared before activate: {:?}", prepared_seqs());
    assert!(prepared_seqs().is_empty(), "no rate yet: activate prepares");

    i.activate(RATE, MAX);
    let me = std::thread::current().id();
    let p = PREPARES.with_borrow(|p| p.clone());
    println!("after activate: {p:?}, receives {}", RECEIVES.get());
    assert_eq!(
        p,
        [(me, RATE, MAX, 1)],
        "once, on this (the main) thread, at its rate"
    );
    assert_eq!(RECEIVES.get(), 1, "taken in activate, before any block");
    assert_eq!(played(&mut i), 1.0);

    let ctx = editor(&mut i);
    ctx.set_extra("impulse", impulse(2));
    println!("after the edit: {:?}", prepared_seqs());
    assert_eq!(prepared_seqs(), [1, 2]);
    assert!(dropped().is_empty(), "nothing freed yet: {:?}", dropped());
    let out = played(&mut i);
    println!("block after the edit played {out}; dropped {:?}", dropped());
    assert_eq!(out, 2.0, "the newest object at the next block");
    assert!(
        dropped().is_empty(),
        "the old one waits for the main thread"
    );
    assert!(i.idle(), "the audio thread asked for the main thread");
    println!("after idle dropped {:?}", dropped());
    assert_eq!(
        dropped(),
        [1],
        "the replaced impulse, freed on the main thread"
    );

    assert!(i.load_state(&blob_with(3)));
    println!("after the load: {:?}", prepared_seqs());
    assert_eq!(prepared_seqs(), [1, 2, 3]);
    assert_eq!(played(&mut i), 3.0);
    i.idle();
    assert_eq!(dropped(), [1, 2]);
    assert!(PREPARES.with_borrow(|p| p.iter().all(|x| x.0 == me)));
    drop(i);
    println!("after destroy dropped {:?}", dropped());
    assert_eq!(dropped(), [1, 2, 3], "the processor's own freed with it");
}

#[test]
fn an_object_replaced_before_a_block_took_it_is_freed_undelivered_on_the_main_thread() {
    let lib = library();
    let mut i = instance(&lib, "testhandover");
    i.activate(RATE, MAX);
    let ctx = editor(&mut i);
    ctx.set_extra("impulse", impulse(2));
    ctx.set_extra("impulse", impulse(3));
    println!(
        "prepared {:?}, dropped {:?}, receives {}",
        prepared_seqs(),
        dropped(),
        RECEIVES.get()
    );
    assert_eq!(
        dropped(),
        [2],
        "freed at once, by the publish that replaced it"
    );
    assert_eq!(RECEIVES.get(), 0);
    assert_eq!(played(&mut i), 3.0);
    assert_eq!(RECEIVES.get(), 1, "only the newest delivered");
    // Nothing came back: the processor held nothing before 3. The carrier still goes back.
    i.idle();
    assert_eq!(dropped(), [2]);
}

#[test]
fn the_audio_path_neither_allocates_nor_frees_while_objects_come_and_go() {
    let lib = library();
    let mut i = instance(&lib, "testhandover");
    i.activate(RATE, MAX);
    let ctx = editor(&mut i);
    played(&mut i);
    let before = zonus_device_sdk::rt_guard::thread_violations();
    for seq in 1..=16 {
        ctx.set_extra("impulse", impulse(seq));
        assert_eq!(played(&mut i), seq as f32);
        i.idle();
    }
    let after = zonus_device_sdk::rt_guard::thread_violations();
    println!(
        "allocations and frees inside process: {}; impulses freed meanwhile: {}",
        after - before,
        dropped().len()
    );
    assert_eq!(after, before);
    assert_eq!(
        dropped(),
        (1..=15).collect::<Vec<_>>(),
        "each old one, outside process"
    );
}

#[test]
fn while_inactive_a_change_waits_for_activate_and_an_undelivered_one_is_freed() {
    let lib = library();
    let mut i = instance(&lib, "testhandover");
    i.activate(RATE, MAX);
    let ctx = editor(&mut i);
    ctx.set_extra("impulse", impulse(7));
    i.deactivate();
    println!("after deactivate dropped {:?}", dropped());
    assert_eq!(dropped(), [7], "never delivered, freed at deactivate");

    assert!(i.load_state(&blob_with(5)));
    ctx.set_extra("impulse", impulse(6));
    println!("while inactive prepared {:?}", prepared_seqs());
    assert_eq!(prepared_seqs(), [7], "nothing prepared while inactive");

    i.activate(96_000.0, 128);
    let p = PREPARES.with_borrow(|p| p.last().copied()).unwrap();
    println!("at activate {p:?}, receives {}", RECEIVES.get());
    assert_eq!(
        (p.1, p.2, p.3),
        (96_000.0, 128, 6),
        "the state now, at the new rate"
    );
    assert_eq!(RECEIVES.get(), 1, "taken directly, on the main thread");
    assert_eq!(played(&mut i), 6.0);
}

// --- the stress test: prepares on one thread racing blocks on another --------------------------

static MADE: AtomicU64 = AtomicU64::new(0);
static FREED: AtomicU64 = AtomicU64::new(0);
/// Deliveries of an object no newer than the one held.
static STALE: AtomicU64 = AtomicU64::new(0);
static DELIVERED: AtomicU64 = AtomicU64::new(0);

struct Counted {
    seq: u64,
    _samples: Vec<f32>,
}

impl Drop for Counted {
    fn drop(&mut self) {
        FREED.fetch_add(1, Ordering::Relaxed);
    }
}

fn prepare_counted(state: &State, _: f64, _: u32) -> Option<Box<dyn Any + Send>> {
    let seq = seq_of(state)?;
    MADE.fetch_add(1, Ordering::Relaxed);
    Some(Box::new(Counted {
        seq,
        _samples: vec![0.0; 256],
    }))
}

struct CountedPlayer {
    current: Option<Box<Counted>>,
}

impl Processor for CountedPlayer {
    fn receive(&mut self, prepared: Box<dyn Any + Send>) -> Option<Box<dyn Any + Send>> {
        let new = match prepared.downcast::<Counted>() {
            Ok(new) => new,
            Err(other) => return Some(other),
        };
        DELIVERED.fetch_add(1, Ordering::Relaxed);
        if self.current.as_ref().is_some_and(|c| c.seq >= new.seq) {
            STALE.fetch_add(1, Ordering::Relaxed);
        }
        self.current.replace(new).map(|o| o as Box<dyn Any + Send>)
    }

    fn process(&mut self, block: &mut Block, _: &[f64]) {
        let seq = self.current.as_ref().map_or(0.0, |c| c.seq as f32);
        block.channel_mut(0).fill(seq);
    }
}

pub static STRESS_DEF: DeviceDef = DeviceDef {
    id: "testhandoverstress",
    name: "Test Handover Stress",
    category: "Utility",
    features: &["audio-effect", "stereo"],
    create: || Box::new(CountedPlayer { current: None }),
    editor: Some(&KEEP),
    prepare: Some(prepare_counted),
    ..DeviceDef::DEFAULTS
};

#[test]
fn prepares_racing_blocks_leak_nothing_free_nothing_twice_and_never_go_back() {
    const EDITS: u64 = 3000;
    let lib = library();
    let mut i = instance(&lib, "testhandoverstress");
    i.activate(RATE, MAX);
    let ctx = editor(&mut i);
    let done = AtomicBool::new(false);
    let before = zonus_device_sdk::rt_guard::thread_violations();
    let mut blocks = 0u64;
    std::thread::scope(|s| {
        // The editor's thread: every edit prepares and publishes, and frees what came back.
        s.spawn(|| {
            for seq in 1..=EDITS {
                ctx.set_extra("impulse", impulse(seq));
            }
            done.store(true, Ordering::Release);
        });
        // This thread is the audio thread, and the host's main loop between blocks.
        let input = [vec![0.0f32; 32], vec![0.0f32; 32]];
        while !done.load(Ordering::Acquire) {
            i.process(&input, &[]);
            blocks += 1;
            if blocks.is_multiple_of(3) {
                i.idle();
            }
            // Now and then slower than the edits, so some objects are replaced before a block
            // takes them, and some are taken as soon as they come.
            if blocks.is_multiple_of(4) {
                std::thread::sleep(std::time::Duration::from_micros(100));
            }
        }
    });
    let last = i.process(&[vec![0.0; 32], vec![0.0; 32]], &[])[0][0];
    i.idle();
    let after = zonus_device_sdk::rt_guard::thread_violations();
    let (made, delivered) = (
        MADE.load(Ordering::Relaxed),
        DELIVERED.load(Ordering::Relaxed),
    );
    println!(
        "{blocks} blocks against {EDITS} edits: made {made}, delivered {delivered}, replaced \
         undelivered {}, freed {} (one still held), stale {}, last played {last}, allocations and \
         frees in process {}",
        made - delivered,
        FREED.load(Ordering::Relaxed),
        STALE.load(Ordering::Relaxed),
        after - before
    );
    assert_eq!(
        after, before,
        "nothing allocated or freed on the audio thread"
    );
    assert_eq!(
        STALE.load(Ordering::Relaxed),
        0,
        "never an older one after a newer"
    );
    assert_eq!(last, EDITS as f32, "the newest reached the processor");
    assert_eq!(made, EDITS);
    // How many were delivered and how many replaced first is the clock's: printed above, not
    // asserted (a loaded machine may deliver every one, or very few).
    assert_eq!(
        FREED.load(Ordering::Relaxed),
        made - 1,
        "all but the one held"
    );
    drop(i);
    drop(ctx);
    println!("after destroy freed {}", FREED.load(Ordering::Relaxed));
    assert_eq!(FREED.load(Ordering::Relaxed), made, "no leak");
}

// --- a slow prepare racing a re-activation and a state load ------------------------------------

/// The next prepare to see this set blocks (after it read the state) until `OPEN` is set.
static ARMED: AtomicBool = AtomicBool::new(false);
static INSIDE: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false);
static SLOW_MADE: AtomicU64 = AtomicU64::new(0);
static SLOW_FREED: AtomicU64 = AtomicU64::new(0);

/// An object that says what it was prepared from: the impulse's number and the rate.
struct Tagged {
    seq: u64,
    rate: f64,
}

impl Drop for Tagged {
    fn drop(&mut self) {
        SLOW_FREED.fetch_add(1, Ordering::Relaxed);
    }
}

fn prepare_slowly(state: &State, rate: f64, _: u32) -> Option<Box<dyn Any + Send>> {
    let seq = seq_of(state)?;
    if ARMED.swap(false, Ordering::AcqRel) {
        INSIDE.store(true, Ordering::Release);
        while !OPEN.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
    }
    SLOW_MADE.fetch_add(1, Ordering::Relaxed);
    Some(Box::new(Tagged { seq, rate }))
}

/// Plays the number on its left channel and the rate on its right.
struct TaggedPlayer {
    current: Option<Box<Tagged>>,
}

impl Processor for TaggedPlayer {
    fn receive(&mut self, prepared: Box<dyn Any + Send>) -> Option<Box<dyn Any + Send>> {
        match prepared.downcast::<Tagged>() {
            Ok(new) => self.current.replace(new).map(|o| o as Box<dyn Any + Send>),
            Err(other) => Some(other),
        }
    }

    fn process(&mut self, block: &mut Block, _: &[f64]) {
        let (seq, rate) = self
            .current
            .as_ref()
            .map_or((0.0, 0.0), |t| (t.seq as f32, t.rate as f32));
        block.channel_mut(0).fill(seq);
        block.channel_mut(1).fill(rate);
    }
}

pub static SLOW_DEF: DeviceDef = DeviceDef {
    id: "testhandoverslow",
    name: "Test Handover Slow",
    category: "Utility",
    features: &["audio-effect", "stereo"],
    create: || Box::new(TaggedPlayer { current: None }),
    editor: Some(&KEEP),
    prepare: Some(prepare_slowly),
    ..DeviceDef::DEFAULTS
};

fn blob_for(device: &str, seq: u64) -> Vec<u8> {
    let mut s = State::new(device);
    s.extra.insert("impulse".into(), impulse(seq));
    s.to_bytes()
}

/// (number, rate) the device plays in one block.
fn played_tag(i: &mut Instance) -> (f32, f32) {
    let out = i.process(&[vec![0.0; 64], vec![0.0; 64]], &[]);
    (out[0][0], out[1][0])
}

/// An editor's edit on another thread, held inside its prepare while `meanwhile` runs here; then
/// let go and joined, and one block played.
fn race(i: &mut Instance, ctx: &EditorContext, seq: u64, meanwhile: impl FnOnce(&mut Instance)) {
    ARMED.store(true, Ordering::Release);
    INSIDE.store(false, Ordering::Release);
    OPEN.store(false, Ordering::Release);
    std::thread::scope(|s| {
        let edit = s.spawn(|| ctx.set_extra("impulse", impulse(seq)));
        while !INSIDE.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        meanwhile(i);
        OPEN.store(true, Ordering::Release);
        edit.join().unwrap();
    });
}

#[test]
fn a_slow_prepare_never_wins_over_a_reactivation_or_a_load_that_came_after_it() {
    let lib = library();
    let mut i = instance(&lib, "testhandoverslow");
    assert!(i.load_state(&blob_for("testhandoverslow", 1)));
    i.activate(RATE, MAX);
    let ctx = editor(&mut i);
    assert_eq!(played_tag(&mut i), (1.0, RATE as f32));

    // The edit read its state (2) at 48 kHz; the device is then restarted at 96 kHz, which prepares
    // that same state at the new rate. The edit's object, at the old rate, must not follow it.
    race(&mut i, &ctx, 2, |i| {
        i.deactivate();
        i.activate(96_000.0, MAX);
    });
    let after_restart = played_tag(&mut i);
    println!("after a re-activation during a slow prepare: (number, rate) {after_restart:?}");
    assert_eq!(
        after_restart,
        (2.0, 96_000.0),
        "the re-activation's object, at the new rate"
    );

    // The edit read 3; a state load of 4 on this thread prepares and publishes before it ends.
    race(&mut i, &ctx, 3, |i| {
        assert!(i.load_state(&blob_for("testhandoverslow", 4)))
    });
    let after_load = played_tag(&mut i);
    i.idle();
    println!("after a load during a slow prepare: (number, rate) {after_load:?}");
    assert_eq!(
        after_load,
        (4.0, 96_000.0),
        "the load's object, not the older edit's"
    );
    assert_eq!(
        played_tag(&mut i),
        (4.0, 96_000.0),
        "and nothing stale behind it"
    );

    // The edit read 5; a load of a state with no impulse, whose prepare hands nothing over, comes
    // after it. The edit's object is still stale: the processor keeps what it had.
    let empty = State::new("testhandoverslow").to_bytes();
    race(&mut i, &ctx, 5, |i| assert!(i.load_state(&empty)));
    let after_empty = played_tag(&mut i);
    i.idle();
    println!("after a load that prepares nothing during a slow prepare: {after_empty:?}");
    assert_eq!(after_empty, (4.0, 96_000.0), "not the older edit's 5");

    drop(i);
    drop(ctx);
    let (made, freed) = (
        SLOW_MADE.load(Ordering::Relaxed),
        SLOW_FREED.load(Ordering::Relaxed),
    );
    println!("made {made}, freed {freed}");
    assert_eq!(made, freed, "the refused ones freed too");
}

#[test]
fn any_edit_beyond_the_parameters_prepares_while_active() {
    let lib = library();
    let mut i = instance(&lib, "testhandover");
    i.activate(RATE, MAX);
    let ctx = editor(&mut i);
    ctx.set_extra("impulse", impulse(1));
    assert_eq!(played(&mut i), 1.0);
    ctx.set_extra("model", "B");
    println!("after another edit: prepared {:?}", prepared_seqs());
    assert_eq!(
        prepared_seqs(),
        [1, 1],
        "prepared again, from the whole state"
    );
    assert_eq!(played(&mut i), 1.0);
    i.idle();
    assert_eq!(
        dropped(),
        [1],
        "the object it replaced, freed on the main thread"
    );
    i.deactivate();
    ctx.set_extra("model", "C");
    println!("while inactive: prepared {:?}", prepared_seqs());
    assert_eq!(prepared_seqs(), [1, 1], "not while inactive");
}

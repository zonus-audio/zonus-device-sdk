//! State prepared off the audio thread and handed to it (`DeviceDef::prepare`,
//! `Processor::receive`), so that neither the allocation nor the free of it happens in `process`.
//! "The publishing thread" below is whichever thread prepared: the main thread (`activate`, a state
//! load) or an editor's, which may be another.
//!
//! Two lock-free slots carry it, each owned by whoever last swapped a pointer out of it:
//!
//! - **The inbox**, one slot. The publishing thread wraps a prepared object in a [`Carrier`] and
//!   swaps it in (`AcqRel`); an older one still there was never delivered, so that thread frees it
//!   then and there. The audio thread takes the slot by swapping in null (`Acquire`, pairing with
//!   the publisher's release, so it sees the object's contents). One swap moves the ownership, so an
//!   object is delivered at most once and never after a newer one was put in: the newer one either
//!   replaced it (and it is freed undelivered) or came after it was taken.
//! - **The returns**, a list. The audio thread hands the object to the processor, puts what the
//!   processor gives back (its old object, or the prepared one it did not take) in the same carrier
//!   and pushes the carrier on a lock-free stack (a compare-exchange loop, `Release` on success,
//!   so the thread that drains sees what it wrote into the carrier). That thread, the main thread
//!   in `on_main_thread` or the publishing thread at its next publish (and `activate` and
//!   `deactivate`), takes the whole stack with one swap of null (`Acquire`) and frees it. Pushes only ever add on top and the only
//!   removal takes everything, so there is no ABA.
//!
//! The audio thread neither allocates nor frees: the carrier was allocated by the publishing
//! thread, the object moves out of it and back in as a pointer, and the carrier itself goes back.
//!
//! **Which prepare wins.** An editor may set a node from any thread, so a prepare can run beside
//! another, or beside a state load or a re-activation at another rate. Each one starts by taking a
//! [`Ticket`] ([`Handover::begin`]): under the `active` lock it moves a generation on and notes the
//! rate. Activating and deactivating move it on too. A prepared object goes into the inbox only
//! under that lock and only while its ticket's generation is still the latest; otherwise it is
//! freed by the thread that made it. So a prepare that began before a newer one (or before a
//! re-activation) is never published after it, and whatever reads the state does so after its
//! ticket: the latest ticket reads the latest state. A newer ticket makes an older prepare stale
//! even when the newer one returns `None`: the processor then keeps what it had, not what the older
//! prepare made of an older state.

use std::any::Any;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::state::State;

/// What a device's `prepare` is: the state now, the rate and the largest block it runs at.
pub(crate) type PrepareFn = fn(&State, f64, u32) -> Option<Box<dyn Any + Send>>;

/// A prepared object on its way to the audio thread, and on its way back.
struct Carrier {
    payload: Option<Box<dyn Any + Send>>,
    /// The next carrier on the return stack.
    next: *mut Carrier,
}

/// What a prepare was started for: the generation it must still be the latest of to be published,
/// and the rate and largest block it prepares at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ticket {
    generation: u64,
    pub rate: f64,
    pub max_frames: u32,
}

struct Active {
    /// The rate and the largest block while the device is active; `None` while it is not, when a
    /// change is prepared at the next `activate` instead.
    config: Option<(f64, u32)>,
    /// Moved on by every ticket, activation and deactivation.
    generation: u64,
}

pub(crate) struct Handover {
    prepare: Option<PrepareFn>,
    active: Mutex<Active>,
    inbox: AtomicPtr<Carrier>,
    returns: AtomicPtr<Carrier>,
}

impl Handover {
    pub fn new(prepare: Option<PrepareFn>) -> Self {
        Self {
            prepare,
            active: Mutex::new(Active {
                config: None,
                generation: 0,
            }),
            inbox: AtomicPtr::new(ptr::null_mut()),
            returns: AtomicPtr::new(ptr::null_mut()),
        }
    }

    /// Whether the device prepares anything at all.
    pub fn prepares(&self) -> bool {
        self.prepare.is_some()
    }

    /// The device's `prepare` with `state` at `rate` and `max_frames`, on the calling thread (the
    /// main thread or an editor's); not the audio thread.
    pub fn run_prepare(
        &self,
        state: &State,
        rate: f64,
        max_frames: u32,
    ) -> Option<Box<dyn Any + Send>> {
        self.prepare
            .and_then(|prepare| prepare(state, rate, max_frames))
    }

    /// Activated at `rate` with blocks of at most `max_frames`, or (`None`) deactivated. Either way
    /// what is still in the inbox is stale (the next activate prepares anew) and is freed, and so is
    /// whatever came back. Main thread, with no `process` running.
    /// Every prepare that began before is stale from here on.
    pub fn set_active(&self, config: Option<(f64, u32)>) {
        let stale = {
            let mut a = self.lock();
            a.config = config;
            a.generation += 1;
            self.inbox.swap(ptr::null_mut(), Ordering::AcqRel)
        };
        free(stale);
        self.drain();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Active> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts a prepare: a ticket at the rate the device is active at, or `None` while it is
    /// inactive. Either way every prepare that began before is stale from here on. Not the audio
    /// thread.
    pub fn begin(&self) -> Option<Ticket> {
        let mut a = self.lock();
        a.generation += 1;
        a.config.map(|(rate, max_frames)| Ticket {
            generation: a.generation,
            rate,
            max_frames,
        })
    }

    /// Puts `payload` in the inbox for the next block when `ticket` is still the latest (no prepare,
    /// activation or deactivation began since); whether it did. An undelivered older one, or this
    /// one when it is stale, is freed here, on the calling thread, and so is whatever came back
    /// since the last call. Not the audio thread.
    pub fn publish(&self, ticket: Ticket, payload: Box<dyn Any + Send>) -> bool {
        let carrier = Box::into_raw(Box::new(Carrier {
            payload: Some(payload),
            next: ptr::null_mut(),
        }));
        let (freed, published) = {
            let a = self.lock();
            if a.generation == ticket.generation && a.config.is_some() {
                // AcqRel: release the new carrier's contents to the audio thread's acquire;
                // acquire the old one's, published from whichever thread.
                (self.inbox.swap(carrier, Ordering::AcqRel), true)
            } else {
                (carrier, false)
            }
        };
        // Outside the lock: freeing an impulse takes time.
        free(freed);
        self.drain();
        published
    }

    /// Frees what the audio thread gave back. Not the audio thread.
    pub fn drain(&self) {
        // Acquire: pairs with the audio thread's release in `deliver`.
        free(self.returns.swap(ptr::null_mut(), Ordering::Acquire));
    }

    /// Hands what the inbox holds to `receive` and puts what it gives back on the return stack;
    /// whether there was anything (and so something to free off the audio thread). Neither allocates
    /// nor frees. The audio thread, inside `process`.
    pub fn deliver(
        &self,
        receive: impl FnOnce(Box<dyn Any + Send>) -> Option<Box<dyn Any + Send>>,
    ) -> bool {
        // Acquire: pairs with the release in `publish`, so the payload is seen whole.
        let carrier = self.inbox.swap(ptr::null_mut(), Ordering::Acquire);
        if carrier.is_null() {
            return false;
        }
        // SAFETY: the swap made this thread the carrier's only owner until it is pushed below.
        let c = unsafe { &mut *carrier };
        if let Some(payload) = c.payload.take() {
            c.payload = receive(payload);
        }
        let mut head = self.returns.load(Ordering::Relaxed);
        loop {
            c.next = head;
            // Release: the acquiring swap in `drain`, on whichever thread, sees `payload` and
            // `next`.
            match self.returns.compare_exchange_weak(
                head,
                carrier,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(now) => head = now,
            }
        }
    }
}

impl Drop for Handover {
    fn drop(&mut self) {
        free(*self.inbox.get_mut());
        free(*self.returns.get_mut());
    }
}

/// Frees a chain of carriers and what they hold.
fn free(mut carrier: *mut Carrier) {
    while !carrier.is_null() {
        // SAFETY: a carrier swapped out of a slot is owned by the swapper alone.
        let c = unsafe { Box::from_raw(carrier) };
        carrier = c.next;
    }
}

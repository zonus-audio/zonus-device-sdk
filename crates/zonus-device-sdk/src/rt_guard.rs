//! The allocation guard of a device's `process`: an
//! allocator that counts every allocation, reallocation and free made on a thread while it is
//! inside `process`.
//!
//! The plugin layer marks the audio thread for the length of each `process` (a thread-local write;
//! nothing more when the allocator is not installed). A device library built for testing installs
//! the allocator and exports the count, which the testkit reads:
//!
//! ```ignore
//! #[cfg(feature = "rt-guard")]
//! #[global_allocator]
//! static GUARD: zonus_device_sdk::rt_guard::RtGuardAlloc = zonus_device_sdk::rt_guard::RtGuardAlloc;
//! #[cfg(feature = "rt-guard")]
//! zonus_device_sdk::export_rt_guard!();
//! ```
//!
//! It counts rather than panics: an allocator must not unwind, and a panic message is itself an
//! allocation.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

thread_local! {
    static IN_PROCESS: Cell<bool> = const { Cell::new(false) };
    static THREAD_VIOLATIONS: Cell<u64> = const { Cell::new(0) };
}

static VIOLATIONS: AtomicU64 = AtomicU64::new(0);

/// How many allocations, reallocations and frees ran inside a `process`, ever, on any thread.
pub fn violations() -> u64 {
    VIOLATIONS.load(Ordering::Relaxed)
}

/// The same, on the calling thread only: what a test that processes on its own thread measures,
/// unaffected by tests running beside it.
pub fn thread_violations() -> u64 {
    THREAD_VIOLATIONS.try_with(Cell::get).unwrap_or(0)
}

fn check() {
    // `try_with`: the allocator runs during thread teardown too, after the flag is gone.
    if IN_PROCESS.try_with(Cell::get).unwrap_or(false) {
        VIOLATIONS.fetch_add(1, Ordering::Relaxed);
        let _ = THREAD_VIOLATIONS.try_with(|c| c.set(c.get() + 1));
    }
}

/// The system allocator, counting what a `process` asks of it.
pub struct RtGuardAlloc;

// SAFETY: every call is forwarded to `System` unchanged; the check touches only a const-initialised
// thread-local `Cell<bool>` and an atomic, neither of which allocates.
unsafe impl GlobalAlloc for RtGuardAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        check();
        // SAFETY: the caller's contract, passed through.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        check();
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        check();
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        check();
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Marks the current thread as inside `process` until dropped; nests.
pub(crate) struct InProcess {
    previous: bool,
}

impl InProcess {
    #[inline]
    pub fn enter() -> Self {
        Self {
            previous: IN_PROCESS.try_with(|c| c.replace(true)).unwrap_or(false),
        }
    }
}

impl Drop for InProcess {
    #[inline]
    fn drop(&mut self) {
        let _ = IN_PROCESS.try_with(|c| c.set(self.previous));
    }
}

/// The symbol the testkit reads the count by (`zonus_rt_guard_violations`). Use it in the device
/// library beside the allocator, under the same feature.
#[macro_export]
macro_rules! export_rt_guard {
    () => {
        #[unsafe(no_mangle)]
        pub extern "C" fn zonus_rt_guard_violations() -> u64 {
            $crate::rt_guard::violations()
        }
    };
}

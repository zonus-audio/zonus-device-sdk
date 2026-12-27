//! Denormal numbers flushed to zero around a device's `process`: a decaying filter or reverb tail otherwise falls into subnormals, which cost
//! a hundred times a normal multiply on x86.
//!
//! The guard sets the CPU's flush-to-zero (and, on x86, denormals-are-zero) bits and puts back what
//! the host had when it goes out of scope.

pub(crate) struct FlushToZero {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    saved: u64,
}

#[cfg(target_arch = "aarch64")]
const FZ: u64 = 1 << 24; // FPCR.FZ

#[cfg(target_arch = "x86_64")]
const FTZ_DAZ: u32 = (1 << 15) | (1 << 6); // MXCSR.FZ | MXCSR.DAZ

impl FlushToZero {
    #[inline]
    pub fn new() -> Self {
        #[cfg(target_arch = "aarch64")]
        {
            let saved: u64;
            // SAFETY: reading and writing FPCR changes only floating-point behaviour on this thread.
            unsafe {
                std::arch::asm!("mrs {}, fpcr", out(reg) saved, options(nomem, nostack));
                std::arch::asm!("msr fpcr, {}", in(reg) saved | FZ, options(nomem, nostack));
            }
            Self { saved }
        }
        #[cfg(target_arch = "x86_64")]
        {
            let mut csr: u32 = 0;
            // SAFETY: as above, for MXCSR.
            unsafe {
                std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut csr, options(nostack));
                let set = csr | FTZ_DAZ;
                std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const set, options(nostack));
            }
            Self {
                saved: u64::from(csr),
            }
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        {
            Self {}
        }
    }
}

impl Drop for FlushToZero {
    #[inline]
    fn drop(&mut self) {
        #[cfg(target_arch = "aarch64")]
        // SAFETY: as in `new`.
        unsafe {
            std::arch::asm!("msr fpcr, {}", in(reg) self.saved, options(nomem, nostack));
        }
        #[cfg(target_arch = "x86_64")]
        // SAFETY: as in `new`.
        unsafe {
            let csr = self.saved as u32;
            std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const csr, options(nostack));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subnormal_product_is_zero_inside_the_guard_and_not_after() {
        let tiny = std::hint::black_box(f32::MIN_POSITIVE);
        let half = std::hint::black_box(0.5f32);
        let inside = {
            let _g = FlushToZero::new();
            std::hint::black_box(tiny * half)
        };
        let after = std::hint::black_box(tiny * half);
        println!("inside {inside:e}, after {after:e}");
        assert_eq!(inside, 0.0, "flushed inside the guard");
        assert!(after > 0.0, "the host's mode is back afterwards");
    }
}

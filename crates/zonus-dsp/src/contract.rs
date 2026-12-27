//! A multiply-add as clang compiles `a * b + c` in the C++ devices: fused into one rounding where
//! the target has a fused multiply-add (clang's default `-ffp-contract=on` contracts within an
//! expression; aarch64 always has the instruction, x86-64 only with FMA enabled), two roundings
//! elsewhere. A port of a C++ device writes each expression clang fused with this, so the two agree
//! to the bit on every target, without paying for a software `fmaf` where no instruction exists.

/// `a * b + c`, rounded once where clang would fuse it, twice where it would not.
#[inline(always)]
pub fn mul_add(a: f32, b: f32, c: f32) -> f32 {
    #[cfg(any(
        target_arch = "aarch64",
        all(target_arch = "x86_64", target_feature = "fma")
    ))]
    {
        a.mul_add(b, c)
    }
    #[cfg(not(any(
        target_arch = "aarch64",
        all(target_arch = "x86_64", target_feature = "fma")
    )))]
    {
        a * b + c
    }
}

/// [`mul_add`] in `f64`, for the C++ devices' arithmetic in `double` (the band pass of the formant,
/// the vocoder and the tone match), which clang contracts as it does `float`.
#[inline(always)]
pub fn mul_add_f64(a: f64, b: f64, c: f64) -> f64 {
    #[cfg(any(
        target_arch = "aarch64",
        all(target_arch = "x86_64", target_feature = "fma")
    ))]
    {
        a.mul_add(b, c)
    }
    #[cfg(not(any(
        target_arch = "aarch64",
        all(target_arch = "x86_64", target_feature = "fma")
    )))]
    {
        a * b + c
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_rounds_once_where_the_target_fuses() {
        // 0.1f * 120 is 12.000000178813934 exactly; rounded alone it is 12.0.
        let fused = super::mul_add(0.1, 120.0, -12.0);
        println!("0.1 * 120 - 12 = {fused:e}");
        if cfg!(target_arch = "aarch64") {
            assert_eq!(fused, 1.788_139_3e-7);
        }
    }

    #[test]
    fn the_f64_one_rounds_once_where_the_target_fuses() {
        // 0.1 * 3 is 0.30000000000000001665 exactly, 2.78e-17 past 0.3; rounded alone it is
        // 0.30000000000000004, and the difference twice that.
        let fused = super::mul_add_f64(0.1, 3.0, -0.3);
        println!("0.1 * 3 - 0.3 = {fused:e}");
        if cfg!(target_arch = "aarch64") {
            assert_eq!(fused, 2.775_557_561_562_891_4e-17);
        }
    }
}

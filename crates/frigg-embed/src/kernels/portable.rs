//! Four values at a time without naming an instruction set, for CPUs that `x86` does not cover.

use super::generic::Simd;
use super::kernels;

pub(super) struct Portable;

/// Applies `$operation` to each lane.
macro_rules! each {
    ($a:ident, $b:ident, $operation:expr) => {{
        let mut result = $a;
        for (a, b) in result.iter_mut().zip($b) {
            *a = $operation(*a, b);
        }
        result
    }};
}

impl Simd for Portable {
    type Vector = [f32; 4];
    const LANES: usize = 4;

    #[inline(always)]
    unsafe fn splat(value: f32) -> [f32; 4] {
        [value; 4]
    }
    #[inline(always)]
    unsafe fn load(from: *const f32) -> [f32; 4] {
        // SAFETY: the caller has four values there, and an array of them needs no other alignment.
        unsafe { *from.cast() }
    }
    #[inline(always)]
    unsafe fn store(to: *mut f32, value: [f32; 4]) {
        // SAFETY: as in `load`.
        unsafe { *to.cast() = value }
    }
    #[inline(always)]
    unsafe fn add(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        each!(a, b, |a, b| a + b)
    }
    #[inline(always)]
    unsafe fn sub(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        each!(a, b, |a, b| a - b)
    }
    #[inline(always)]
    unsafe fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        each!(a, b, |a, b| a * b)
    }
    #[inline(always)]
    unsafe fn mul_add(a: [f32; 4], b: [f32; 4], c: [f32; 4]) -> [f32; 4] {
        let product = each!(a, b, |a, b| a * b);
        each!(product, c, |product, c| product + c)
    }
    #[inline(always)]
    unsafe fn min(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        each!(a, b, |a, b| if a < b { a } else { b })
    }
    #[inline(always)]
    unsafe fn max(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        each!(a, b, |a, b| if a > b { a } else { b })
    }
    #[inline(always)]
    unsafe fn low_bits_as_exponent(value: [f32; 4]) -> [f32; 4] {
        value.map(|value| f32::from_bits(value.to_bits() << 23))
    }
}

// The 16 registers of SSE2: 8 sums, 2 columns, 1 factor and room for products.
kernels!(PORTABLE, Portable, rows: 4, vectors: 2);

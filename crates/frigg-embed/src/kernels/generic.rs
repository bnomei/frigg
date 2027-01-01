//! SIMD kernels inlined into target-feature wrappers so the compiler can emit
//! instructions for the selected CPU.

use super::Rows;

/// SIMD operations shared by the register kernels.
///
/// # Safety
///
/// The CPU must support the selected instruction set. `load` and `store` require
/// `LANES` readable or writable `f32` values, with no extra vector alignment.
pub(super) trait Simd {
    type Vector: Copy;
    const LANES: usize;

    unsafe fn splat(value: f32) -> Self::Vector;
    unsafe fn load(from: *const f32) -> Self::Vector;
    unsafe fn store(to: *mut f32, value: Self::Vector);
    unsafe fn add(a: Self::Vector, b: Self::Vector) -> Self::Vector;
    unsafe fn sub(a: Self::Vector, b: Self::Vector) -> Self::Vector;
    unsafe fn mul(a: Self::Vector, b: Self::Vector) -> Self::Vector;
    /// `a * b + c` with a single rounding on fused implementations.
    unsafe fn mul_add(a: Self::Vector, b: Self::Vector, c: Self::Vector) -> Self::Vector;
    unsafe fn min(a: Self::Vector, b: Self::Vector) -> Self::Vector;
    unsafe fn max(a: Self::Vector, b: Self::Vector) -> Self::Vector;
    /// The floats whose exponent and sign bits are the lowest nine bits of `value`.
    unsafe fn low_bits_as_exponent(value: Self::Vector) -> Self::Vector;
}

/// `out += left · right`. See [`super::Kernels::multiply`].
#[inline(always)]
pub(super) unsafe fn multiply<S: Simd, const ROWS: usize, const VECTORS: usize>(
    rows: usize,
    depth: usize,
    left: Rows,
    right: &[f32],
    out: &mut [f32],
    out_stride: usize,
    columns: usize,
) {
    let panel = VECTORS * S::LANES;
    let tiles = rows.div_ceil(ROWS);
    for column in (0..columns).step_by(panel) {
        // Distribute leftover rows across tiles to avoid a short final tile.
        for number in 0..tiles {
            let row = number * rows / tiles;
            let height = (number + 1) * rows / tiles - row;
            macro_rules! tile {
                ($($count:literal)*) => {
                    match height {
                        // SAFETY: the caller checked that the rows of `left` and `out` and the
                        // panel at `column` lie inside their slices.
                        $($count if $count <= ROWS => unsafe {
                            tile::<S, $count, VECTORS>(
                                depth,
                                left.values.as_ptr().add(row * left.stride),
                                left.stride,
                                right.as_ptr().add(column * depth),
                                out.as_mut_ptr().add(row * out_stride + column),
                                out_stride,
                            )
                        },)*
                        _ => unreachable!("a tile has 1 to {ROWS} rows"),
                    }
                };
            }
            tile!(1 2 3 4 5 6 7 8 9 10 11 12 13 14);
        }
    }
}

/// Accumulate one register-sized tile of the matrix product.
#[inline(always)]
unsafe fn tile<S: Simd, const ROWS: usize, const VECTORS: usize>(
    depth: usize,
    left: *const f32,
    left_stride: usize,
    right: *const f32,
    out: *mut f32,
    out_stride: usize,
) {
    // SAFETY: `multiply` passes ROWS complete rows of `left` and `out`. At each
    // depth step the packed right panel spans exactly VECTORS full SIMD loads.
    unsafe {
        let mut sums = [[S::splat(0.0); VECTORS]; ROWS];
        for (row, sums) in sums.iter_mut().enumerate() {
            for (vector, sum) in sums.iter_mut().enumerate() {
                *sum = S::load(out.add(row * out_stride + vector * S::LANES));
            }
        }
        for step in 0..depth {
            let mut factors = [S::splat(0.0); VECTORS];
            for (vector, factor) in factors.iter_mut().enumerate() {
                *factor = S::load(right.add((step * VECTORS + vector) * S::LANES));
            }
            for (row, sums) in sums.iter_mut().enumerate() {
                let value = S::splat(*left.add(row * left_stride + step));
                for (sum, factor) in sums.iter_mut().zip(factors) {
                    *sum = S::mul_add(value, factor, *sum);
                }
            }
        }
        for (row, sums) in sums.iter().enumerate() {
            for (vector, sum) in sums.iter().enumerate() {
                S::store(out.add(row * out_stride + vector * S::LANES), *sum);
            }
        }
    }
}

/// Approximates exp(x) on [-87, 0] with relative error below 2e-7.
/// For x = n · ln 2 + r, use a degree-5 minimax fit on |r| ≤ ln 2 / 2
/// and encode the factor 2ⁿ directly in the exponent bits.
#[inline(always)]
unsafe fn exp<S: Simd>(x: S::Vector) -> S::Vector {
    // Adding this rounds to an integer and leaves n + 127, a float's exponent, in the lowest bits.
    const ROUND: f32 = 12_582_912.0 + 127.0;
    // ln 2, split so that n times the first part is exact.
    const LN_2_HIGH: f32 = 355.0 / 512.0;
    const LN_2_LOW: f32 = (std::f64::consts::LN_2 - 355.0 / 512.0) as f32;
    // SAFETY: softmax and GELU dispatch only to instruction sets supported by the host.
    unsafe {
        let shifted = S::mul_add(x, S::splat(std::f32::consts::LOG2_E), S::splat(ROUND));
        let n = S::sub(shifted, S::splat(ROUND));
        let r = S::mul_add(n, S::splat(-LN_2_HIGH), x);
        let r = S::mul_add(n, S::splat(-LN_2_LOW), r);
        let power = polynomial::<S, 6>(
            r,
            [
                1.0,
                0.9999997,
                0.49998894,
                0.16667575,
                0.04191543,
                0.008297648,
            ],
        );
        S::mul(power, S::low_bits_as_exponent(shifted))
    }
}

/// Coefficients are in ascending order of degree.
#[inline(always)]
unsafe fn polynomial<S: Simd, const N: usize>(x: S::Vector, coefficients: [f32; N]) -> S::Vector {
    // SAFETY: all arithmetic uses the same CPU features as the caller's SIMD kernel.
    unsafe {
        let mut sum = S::splat(coefficients[N - 1]);
        for coefficient in coefficients[..N - 1].iter().rev() {
            sum = S::mul_add(sum, x, S::splat(*coefficient));
        }
        sum
    }
}

#[inline(always)]
pub(super) unsafe fn softmax<S: Simd>(values: &mut [f32], scale: f32) {
    let start = values.as_mut_ptr();
    // SAFETY: `Kernels::softmax` requires a nonempty slice of whole panels,
    // so every pass can read and write a full vector at the last offset.
    unsafe {
        let mut max = S::splat(f32::NEG_INFINITY);
        for at in (0..values.len()).step_by(S::LANES) {
            max = S::max(max, S::load(start.add(at)));
        }
        let max = S::splat(lanes::<S>(max).fold(f32::NEG_INFINITY, f32::max));
        let mut sum = S::splat(0.0);
        for at in (0..values.len()).step_by(S::LANES) {
            let x = S::mul(S::sub(S::load(start.add(at)), max), S::splat(scale));
            let power = exp::<S>(S::max(x, S::splat(-87.0)));
            S::store(start.add(at), power);
            sum = S::add(sum, power);
        }
        let factor = S::splat(1.0 / lanes::<S>(sum).sum::<f32>());
        for at in (0..values.len()).step_by(S::LANES) {
            S::store(start.add(at), S::mul(S::load(start.add(at)), factor));
        }
    }
}

#[inline(always)]
unsafe fn lanes<S: Simd>(vector: S::Vector) -> impl Iterator<Item = f32> {
    let mut values = [0.0; 16];
    assert!(S::LANES <= values.len());
    // SAFETY: a vector has at most 16 values.
    unsafe { S::store(values.as_mut_ptr(), vector) };
    values.into_iter().take(S::LANES)
}

/// GELU(x) = max(x, 0) − a·Q(a), where a = |x| and Q is the standard normal tail.
/// Approximate Q(a) by exp(−a²/2) times a minimax polynomial, clamping a to 6.
#[inline(always)]
pub(super) unsafe fn gelu<S: Simd>(values: &mut [f32]) {
    let start = values.as_mut_ptr();
    for at in (0..values.len()).step_by(S::LANES) {
        // SAFETY: `Kernels::gelu` requires whole panels, so the last vector fits.
        unsafe {
            let x = S::load(start.add(at));
            let zero = S::splat(0.0);
            let positive = S::max(x, zero);
            let a = S::min(S::max(x, S::sub(zero, x)), S::splat(6.0));
            let power = exp::<S>(S::mul(S::mul(a, a), S::splat(-0.5)));
            let tail = polynomial::<S, 11>(
                a,
                [
                    0.49999666,
                    -0.39887568,
                    0.24953897,
                    -0.1313901,
                    0.059293,
                    -0.022460414,
                    0.0067917705,
                    -0.0015312088,
                    0.00023616533,
                    -2.1875183e-5,
                    9.079439e-7,
                ],
            );
            S::store(
                start.add(at),
                S::sub(positive, S::mul(a, S::mul(power, tail))),
            );
        }
    }
}

#[inline(always)]
pub(super) unsafe fn add_and_normalize<S: Simd>(
    row: &mut [f32],
    other: &[f32],
    scale: &[f32],
    bias: &[f32],
) {
    /// LayerNorm adds this to the variance even for constant rows.
    const EPSILON: f32 = 1e-12;
    let count = row.len() as f32;
    let start = row.as_mut_ptr();
    // SAFETY: `Kernels::add_and_normalize` checks that all four slices have
    // the same length in whole panels. Each offset covers a full vector in each slice.
    unsafe {
        let mut sum = S::splat(0.0);
        for at in (0..row.len()).step_by(S::LANES) {
            let value = S::add(S::load(start.add(at)), S::load(other.as_ptr().add(at)));
            S::store(start.add(at), value);
            sum = S::add(sum, value);
        }
        let mean = S::splat(lanes::<S>(sum).sum::<f32>() / count);
        let mut squares = S::splat(0.0);
        for at in (0..row.len()).step_by(S::LANES) {
            let value = S::sub(S::load(start.add(at)), mean);
            S::store(start.add(at), value);
            squares = S::mul_add(value, value, squares);
        }
        let variance = lanes::<S>(squares).sum::<f32>() / count;
        let factor = S::splat(1.0 / (variance + EPSILON).sqrt());
        for at in (0..row.len()).step_by(S::LANES) {
            let value = S::mul(S::load(start.add(at)), factor);
            let scale = S::load(scale.as_ptr().add(at));
            let bias = S::load(bias.as_ptr().add(at));
            S::store(start.add(at), S::mul_add(value, scale, bias));
        }
    }
}

#![allow(unsafe_code)]
//! Runtime dispatch for MiniLM matrix and vector kernels. [`Kernels::detect`] selects
//! supported CPU features, and the safe wrappers check slice lengths before calling
//! the architecture-specific implementations.

#[cfg(target_arch = "aarch64")]
mod aarch64;
mod generic;
mod portable;
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
mod sme;
#[cfg(target_arch = "x86_64")]
mod x86;

/// Row starts are `stride` floats apart, independent of the active depth.
#[derive(Clone, Copy)]
pub(crate) struct Rows<'a> {
    pub(crate) values: &'a [f32],
    pub(crate) stride: usize,
}

/// Rows, depth, left, right, out, distance between the rows of out, columns.
type Multiply = unsafe fn(usize, usize, Rows, &[f32], &mut [f32], usize, usize);
/// Row, other, scale, bias.
type AddAndNormalize = unsafe fn(&mut [f32], &[f32], &[f32], &[f32]);

/// Compiled kernels for one instruction set.
///
/// Dispatch requires CPU support and the slice bounds checked by the safe wrappers.
#[derive(Clone, Copy)]
pub(crate) struct Kernels {
    /// Columns of one panel. A multiple of the vector length and a divisor of 32.
    pub(crate) panel: usize,
    /// A shared matrix unit processes `panel` rows at a time across all cores.
    pub(crate) one_for_all_cores: bool,
    multiply: Multiply,
    softmax: unsafe fn(&mut [f32], f32),
    gelu: unsafe fn(&mut [f32]),
    add_and_normalize: AddAndNormalize,
}

impl Kernels {
    /// Chooses the preferred supported kernels, falling back to portable SIMD.
    pub(crate) fn detect() -> Self {
        Self::supported().pop().unwrap_or(portable::PORTABLE)
    }

    /// Supported kernels in increasing order of preference.
    pub(crate) fn supported() -> Vec<Self> {
        let mut kernels = vec![portable::PORTABLE];
        #[cfg(target_arch = "x86_64")]
        {
            if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
                kernels.push(x86::AVX2);
            }
            if is_x86_feature_detected!("avx512f") {
                kernels.push(x86::AVX512);
            }
        }
        #[cfg(target_arch = "aarch64")]
        kernels.push(aarch64::NEON);
        #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
        if sme::is_supported() {
            kernels.push(sme::SME2);
        }
        kernels
    }

    /// Accumulates `left × right` into `out`.
    ///
    /// `right` stores `depth` rows in column panels, each `self.panel` values wide.
    /// Summing in depth order keeps rounding independent of the number of rows.
    pub(crate) fn multiply(
        &self,
        rows: usize,
        depth: usize,
        left: Rows,
        right: &[f32],
        out: &mut [f32],
        out_stride: usize,
    ) {
        if rows == 0 {
            return;
        }
        assert!(depth > 0 && right.len().is_multiple_of(depth * self.panel));
        let columns = right.len() / depth;
        assert!(left.values.len() >= (rows - 1) * left.stride + depth);
        assert!(out.len() >= (rows - 1) * out_stride + columns);
        // SAFETY: the lengths are checked above, and `self` only exists for a CPU that supports it.
        unsafe { (self.multiply)(rows, depth, left, right, out, out_stride, columns) }
    }

    /// Applies softmax after scaling the logits.
    pub(crate) fn softmax(&self, values: &mut [f32], scale: f32) {
        assert!(!values.is_empty() && values.len().is_multiple_of(self.panel));
        // SAFETY: the length is a multiple of the vector length, and the CPU supports `self`.
        unsafe { (self.softmax)(values, scale) }
    }

    /// Applies the Gaussian error linear unit, x·Φ(x), in place.
    pub(crate) fn gelu(&self, values: &mut [f32]) {
        assert!(values.len().is_multiple_of(self.panel));
        // SAFETY: the length is a multiple of the vector length, and the CPU supports `self`.
        unsafe { (self.gelu)(values) }
    }

    /// Adds the residual `other` to `row` before applying LayerNorm.
    pub(crate) fn add_and_normalize(
        &self,
        row: &mut [f32],
        other: &[f32],
        scale: &[f32],
        bias: &[f32],
    ) {
        assert!(row.len().is_multiple_of(self.panel));
        assert!([other.len(), scale.len(), bias.len()] == [row.len(); 3]);
        // SAFETY: the lengths are equal and a multiple of the vector length, and the CPU supports
        // `self`.
        unsafe { (self.add_and_normalize)(row, other, scale, bias) }
    }
}

/// Defines the [`Kernels`] of one instruction set by compiling `generic` with its features.
macro_rules! kernels {
    ($name:ident, $simd:ty, rows: $rows:literal, vectors: $vectors:literal $(, $feature:literal)?) => {
        pub(super) const $name: super::Kernels = {
            use super::{Rows, generic};

            // SAFETY: these entry points forward the checked slices and strides
            // unchanged. The panel width below matches the chosen SIMD type.
            $(#[target_feature(enable = $feature)])?
            unsafe fn multiply(
                rows: usize,
                depth: usize,
                left: Rows,
                right: &[f32],
                out: &mut [f32],
                out_stride: usize,
                columns: usize,
            ) {
                unsafe {
                    generic::multiply::<$simd, $rows, $vectors>(
                        rows, depth, left, right, out, out_stride, columns,
                    )
                }
            }
            $(#[target_feature(enable = $feature)])?
            unsafe fn softmax(values: &mut [f32], scale: f32) {
                unsafe { generic::softmax::<$simd>(values, scale) }
            }
            $(#[target_feature(enable = $feature)])?
            unsafe fn gelu(values: &mut [f32]) {
                unsafe { generic::gelu::<$simd>(values) }
            }
            $(#[target_feature(enable = $feature)])?
            unsafe fn add_and_normalize(
                row: &mut [f32],
                other: &[f32],
                scale: &[f32],
                bias: &[f32],
            ) {
                unsafe { generic::add_and_normalize::<$simd>(row, other, scale, bias) }
            }
            super::Kernels {
                panel: $vectors * <$simd as generic::Simd>::LANES,
                one_for_all_cores: false,
                multiply,
                softmax,
                gelu,
                add_and_normalize,
            }
        };
    };
}
use kernels;

#[cfg(test)]
pub(crate) mod tests;

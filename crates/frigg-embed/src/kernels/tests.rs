//! Every kernel that this CPU can run, against the formulas in 64 bits.

use super::*;

/// x times the normal distribution function, from the power series of the error function.
pub(crate) fn plain_gelu(x: f64) -> f64 {
    let z = x.abs().min(9.0) / std::f64::consts::SQRT_2;
    // All terms of this form of the series are positive, so nothing cancels.
    let (mut term, mut sum) = (z, z);
    for n in 1..400 {
        term *= 2.0 * z * z / f64::from(2 * n + 1);
        sum += term;
    }
    let erf = (std::f64::consts::FRAC_2_SQRT_PI * (-z * z).exp() * sum).min(1.0);
    x * 0.5 * (1.0 + erf.copysign(x))
}

fn values(count: usize, from: f32, to: f32) -> Vec<f32> {
    (0..count)
        .map(|at| from + (to - from) * ((at * 7919 % 10007) as f32 / 10007.0))
        .collect()
}

#[test]
fn multiply_adds_the_product_and_touches_nothing_else() {
    for kernels in Kernels::supported() {
        for rows in 0..=70_usize {
            for (depth, panels) in [(1, 1), (5, 3), (32, 2)] {
                let columns = panels * kernels.panel;
                let (left_stride, out_stride) = (depth + 3, columns + 2);
                // The slices end with the last value that may be read or written.
                let end = |stride: usize, width: usize| {
                    rows.checked_sub(1).map_or(0, |last| last * stride + width)
                };
                let left = values(end(left_stride, depth), -1.0, 1.0);
                let right = values(depth * columns, -2.0, 1.0);
                let before = values(end(out_stride, columns), -1.0, 3.0);
                let mut out = before.clone();
                let left_rows = Rows {
                    values: &left,
                    stride: left_stride,
                };
                kernels.multiply(rows, depth, left_rows, &right, &mut out, out_stride);
                for (at, (value, before)) in out.iter().zip(&before).enumerate() {
                    let (row, column) = (at / out_stride, at % out_stride);
                    if column >= columns {
                        assert_eq!(value, before);
                        continue;
                    }
                    let (panel, lane) = (column / kernels.panel, column % kernels.panel);
                    let sum = (0..depth).fold(f64::from(*before), |sum, step| {
                        let right = right[(panel * depth + step) * kernels.panel + lane];
                        sum + f64::from(left[row * left_stride + step]) * f64::from(right)
                    });
                    assert!((f64::from(*value) - sum).abs() < 1e-5);
                }
            }
        }
    }
}

#[test]
fn softmax_is_close_and_ignores_padding() {
    for kernels in Kernels::supported() {
        for scale in [0.01, 1.0, 40.0] {
            let mut row = values(3 * kernels.panel, -6.0, 5.0);
            let length = row.len() - 5;
            row[length..].fill(f32::MIN);
            let power = |value: &f32| ((f64::from(*value) - 5.0) * f64::from(scale)).exp();
            let powers = row[..length].iter().map(power).collect::<Vec<_>>();
            let sum = powers.iter().sum::<f64>();
            kernels.softmax(&mut row, scale);
            for (value, power) in row.iter().zip(&powers) {
                assert!((f64::from(*value) - power / sum).abs() < 1e-6);
            }
            assert!(row[length..].iter().all(|value| *value < 1e-30));
        }
    }
}

#[test]
fn gelu_is_close_everywhere() {
    for kernels in Kernels::supported() {
        let mut row = values(320 * kernels.panel, -15.0, 15.0);
        row[..7].copy_from_slice(&[0.0, -0.0, 1e-30, -5.9999, -6.0001, 1e20, -1000.0]);
        let before = row.clone();
        kernels.gelu(&mut row);
        for (value, x) in row.iter().zip(&before) {
            let expected = plain_gelu(f64::from(*x));
            let difference = (f64::from(*value) - expected).abs();
            assert!(
                difference < 4e-7 * expected.abs().max(1.0),
                "{x}: {value} instead of {expected}"
            );
        }
    }
}

#[test]
fn normalize_gives_mean_and_variance() {
    for kernels in Kernels::supported() {
        let count = 2 * kernels.panel;
        let (mut row, other) = (values(count, 2.0, 9.0), values(count, -3.0, 1.0));
        let (scale, bias) = (values(count, 0.5, 2.0), values(count, -1.0, 1.0));
        let sum = row.iter().zip(&other).map(|(a, b)| f64::from(a + b));
        let sum = sum.collect::<Vec<_>>();
        let mean = sum.iter().sum::<f64>() / count as f64;
        let variance = sum.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / count as f64;
        kernels.add_and_normalize(&mut row, &other, &scale, &bias);
        for at in 0..count {
            let expected = (sum[at] - mean) / variance.sqrt() * f64::from(scale[at]);
            let difference = f64::from(row[at]) - expected - f64::from(bias[at]);
            assert!(difference.abs() < 2e-6);
        }
        // Equal values have no variance to divide by.
        row.fill(3.0);
        kernels.add_and_normalize(&mut row, &vec![0.0; count], &scale, &bias);
        assert_eq!(row, bias);
    }
}

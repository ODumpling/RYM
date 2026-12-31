//! The few operations of a neural network, on matrices that are rows after rows.
//!
//! The big ones come from Accelerate, which every Mac has. So there is no other machine learning
//! library in the process that could clash with the ggml of whisper.cpp.

use std::ffi::c_int;

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn cblas_sgemm(
        order: c_int,
        transpose_a: c_int,
        transpose_b: c_int,
        rows: c_int,
        columns: c_int,
        inner: c_int,
        alpha: f32,
        a: *const f32,
        row_a: c_int,
        b: *const f32,
        row_b: c_int,
        beta: f32,
        out: *mut f32,
        row_out: c_int,
    );
    fn vvexpf(out: *mut f32, x: *const f32, length: *const c_int);
}

const ROW_MAJOR: c_int = 101;
const PLAIN: c_int = 111;
const TRANSPOSED: c_int = 112;

/// Each row of `out` becomes the products of that row of `a` with every row of `b`.
pub fn multiply_rows(a: &[f32], b: &[f32], width: usize, out: &mut [f32]) {
    multiply(a, width, b, TRANSPOSED, width, out, b.len() / width);
}

/// The matrix product. `inner` is the width of `a`.
pub fn product(a: &[f32], b: &[f32], inner: usize, out: &mut [f32]) {
    let columns = b.len() / inner;
    multiply(a, inner, b, PLAIN, columns, out, columns);
}

fn multiply(
    a: &[f32],
    inner: usize,
    b: &[f32],
    transpose_b: c_int,
    row_b: usize,
    out: &mut [f32],
    columns: usize,
) {
    let rows = a.len() / inner;
    assert!(a.len() == rows * inner && b.len() == inner * columns && out.len() == rows * columns);
    if out.is_empty() {
        return;
    }
    let int = |size: usize| c_int::try_from(size).expect("a matrix is too big");
    // SAFETY: The assertion above checked the three sizes that this reads and writes.
    unsafe {
        cblas_sgemm(
            ROW_MAJOR,
            PLAIN,
            transpose_b,
            int(rows),
            int(columns),
            int(inner),
            1.0,
            a.as_ptr(),
            int(inner),
            b.as_ptr(),
            int(row_b),
            0.0,
            out.as_mut_ptr(),
            int(columns),
        );
    }
}

fn exp(values: &mut [f32]) {
    let length = c_int::try_from(values.len()).expect("too many values");
    // SAFETY: It reads and writes `length` values, and may do that in place.
    unsafe { vvexpf(values.as_mut_ptr(), values.as_ptr(), &length) }
}

/// The sum of all `f(x)`. It adds in 16 lanes, which the compiler turns into vector instructions. One
/// lane would be far slower.
fn sum(values: &[f32], f: impl Fn(f32) -> f32) -> f32 {
    let (blocks, rest) = values.as_chunks::<16>();
    let mut lanes = [0.0; 16];
    for block in blocks {
        lanes
            .iter_mut()
            .zip(block)
            .for_each(|(lane, x)| *lane += f(*x));
    }
    lanes.iter().sum::<f32>() + rest.iter().map(|x| f(*x)).sum::<f32>()
}

/// In lanes too.
fn largest(values: &[f32]) -> f32 {
    let (blocks, rest) = values.as_chunks::<16>();
    let mut lanes = [f32::NEG_INFINITY; 16];
    for block in blocks {
        lanes
            .iter_mut()
            .zip(block)
            .for_each(|(lane, x)| *lane = lane.max(*x));
    }
    lanes
        .iter()
        .chain(rest)
        .copied()
        .fold(f32::NEG_INFINITY, f32::max)
}

pub fn softmax(row: &mut [f32]) {
    let most = largest(row);
    row.iter_mut().for_each(|value| *value -= most);
    exp(row);
    let sum = sum(row, |x| x);
    row.iter_mut().for_each(|value| *value /= sum);
}

/// x · P(X ≤ x) for a normal distribution. `spare` can hold anything.
pub fn gelu(values: &mut [f32], spare: &mut Vec<f32>) {
    // Abramowitz and Stegun, 7.1.26. The error is below 1.5e-7.
    const P: f32 = 0.327_591_1;
    const A: [f32; 5] = [
        0.254_829_6,
        -0.284_496_74,
        1.421_413_7,
        -1.453_152,
        1.061_405_4,
    ];
    spare.clear();
    spare.extend(values.iter().map(|x| -x * x / 2.0));
    exp(spare);
    for (x, power) in values.iter_mut().zip(spare) {
        let t = 1.0 / (1.0 + P * x.abs() * std::f32::consts::FRAC_1_SQRT_2);
        let series = A.iter().rev().fold(0.0, |sum, a| (sum + a) * t);
        let tail = series * *power / 2.0;
        *x *= if *x < 0.0 { tail } else { 1.0 - tail };
    }
}

/// Gives each row of `rows` the mean 0 and the variance 1, then the learned scale and shift.
pub fn normalize(rows: &mut [f32], scale: &[f32], shift: &[f32]) {
    let width = scale.len();
    for row in rows.chunks_exact_mut(width) {
        let mean = sum(row, |x| x) / width as f32;
        let variance = sum(row, |x| (x - mean) * (x - mean)) / width as f32;
        let factor = 1.0 / (variance + 1e-5).sqrt();
        for ((x, scale), shift) in row.iter_mut().zip(scale).zip(shift) {
            *x = (*x - mean) * factor * scale + shift;
        }
    }
}

pub fn add(to: &mut [f32], values: &[f32]) {
    to.iter_mut()
        .zip(values)
        .for_each(|(to, value)| *to += value);
}

pub fn add_to_rows(rows: &mut [f32], shift: &[f32]) {
    rows.chunks_exact_mut(shift.len())
        .for_each(|row| add(row, shift));
}

pub fn relu(values: &mut [f32]) {
    values.iter_mut().for_each(|value| *value = value.max(0.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_operations_are_right_for_every_length() {
        for length in [1, 15, 16, 17, 40] {
            let mut row: Vec<f32> = (0..length).map(|x| x as f32 / 10.0 - 1.0).collect();
            let sum: f32 = row.iter().map(|x| x.exp()).sum();
            let expected: Vec<f32> = row.iter().map(|x| x.exp() / sum).collect();
            softmax(&mut row);
            assert!(
                row.iter()
                    .zip(expected)
                    .all(|(is, expected)| (is - expected).abs() < 1e-6)
            );
        }
        let mut row: Vec<f32> = (0..40).map(|x| x as f32).collect();
        normalize(&mut row, &[2.0; 40], &[1.0; 40]);
        let mean = row.iter().sum::<f32>() / 40.0;
        let variance = row.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / 40.0;
        assert!(
            (mean - 1.0).abs() < 1e-5 && (variance - 4.0).abs() < 1e-4,
            "{mean} {variance}"
        );
    }

    #[test]
    fn gelu_is_the_exact_one() {
        // From scipy.stats.norm: x * cdf(x).
        let mut values = [-3.0, -1.0, 0.0, 0.5, 2.0];
        gelu(&mut values, &mut Vec::new());
        let expected = [-0.004_049_69, -0.158_655_25, 0.0, 0.345_731_23, 1.954_499_7];
        assert!(
            values
                .iter()
                .zip(expected)
                .all(|(is, expected)| (is - expected).abs() < 1e-6),
            "{values:?}"
        );
    }

    #[test]
    fn products_take_rows_or_columns() {
        let (a, b) = ([1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]);
        let mut out = [0.0; 4];
        product(&a, &b, 2, &mut out);
        assert_eq!(out, [19.0, 22.0, 43.0, 50.0]);
        multiply_rows(&a, &b, 2, &mut out);
        assert_eq!(out, [17.0, 23.0, 39.0, 53.0]);
    }
}

//! Accelerate, which every Mac has.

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

/// The matrix product, where `inner` is the width of `a`. With `by_rows`, the columns of the second
/// matrix are the rows of `b`.
pub fn multiply(a: &[f32], inner: usize, b: &[f32], by_rows: bool, out: &mut [f32]) {
    let (rows, columns) = (a.len() / inner, b.len() / inner);
    let (transpose_b, row_b) = if by_rows {
        (TRANSPOSED, inner)
    } else {
        (PLAIN, columns)
    };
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

/// Replaces each value by its exponential.
pub fn exp(values: &mut [f32]) {
    let length = c_int::try_from(values.len()).expect("too many values");
    // SAFETY: It reads and writes `length` values, and may do that in place.
    unsafe { vvexpf(values.as_mut_ptr(), values.as_ptr(), &length) }
}

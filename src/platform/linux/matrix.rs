//! Plain Rust that picks the vector instructions of the processor when it runs.

/// The matrix product, where `inner` is the width of `a`. With `by_rows`, the columns of the second
/// matrix are the rows of `b`.
pub fn multiply(a: &[f32], inner: usize, b: &[f32], by_rows: bool, out: &mut [f32]) {
    let (rows, columns) = (a.len() / inner, b.len() / inner);
    assert!(a.len() == rows * inner && b.len() == inner * columns && out.len() == rows * columns);
    let (row_b, column_b) = if by_rows { (1, inner) } else { (columns, 1) };
    // SAFETY: The assertion above checked the three sizes that this reads and writes.
    unsafe {
        matrixmultiply::sgemm(
            rows,
            inner,
            columns,
            1.0,
            a.as_ptr(),
            inner as isize,
            1,
            b.as_ptr(),
            row_b as isize,
            column_b as isize,
            0.0,
            out.as_mut_ptr(),
            columns as isize,
            1,
        );
    }
}

/// Replaces each value by its exponential.
pub fn exp(values: &mut [f32]) {
    values.iter_mut().for_each(|value| *value = value.exp());
}

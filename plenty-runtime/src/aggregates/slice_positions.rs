//! Slice arithmetic shared by the runtime and scoped allocator analysis.
use crate::collection_opcodes::{SLICE_START, SLICE_STOP};

/// The positions `[start:stop:step]` selects from `len` elements: the first
/// position, then `count` positions `step` apart. This is CPython's
/// `PySlice_AdjustIndices`: a negative bound counts from the end, and an
/// out-of-range bound clamps to just before the first element or just after
/// the last in the step's direction. `flags` says which bounds were written
/// (`SLICE_START`, `SLICE_STOP`). Wide arithmetic keeps extreme bounds exact.
pub(crate) fn slice_positions(
    len: usize,
    start: i64,
    stop: i64,
    step: i64,
    flags: i64,
) -> (usize, i64, usize) {
    assert!(step != 0, "slice step cannot be zero");
    let len = len as i128;
    let forward = step > 0;
    let (low, high) = if forward { (0, len) } else { (-1, len - 1) };
    let adjust = |bound: i64| {
        let bound = bound as i128;
        if bound < 0 {
            (bound + len).max(low)
        } else {
            bound.min(high)
        }
    };
    let first = if flags & SLICE_START != 0 {
        adjust(start)
    } else if forward {
        0
    } else {
        len - 1
    };
    let end = if flags & SLICE_STOP != 0 {
        adjust(stop)
    } else if forward {
        len
    } else {
        -1
    };
    // Both distances fit in `u64`, so the division stays narrow.
    let stride = step.unsigned_abs();
    let count = if forward && first < end {
        (end - first - 1) as u64 / stride + 1
    } else if !forward && end < first {
        (first - end - 1) as u64 / stride + 1
    } else {
        0
    };
    if count == 0 {
        return (0, step, 0);
    }
    (first as usize, step, count as usize)
}

/// The `k`th position of a non-empty slice from `slice_positions`.
pub(crate) fn slice_position(first: usize, step: i64, k: usize) -> usize {
    (first as i128 + k as i128 * step as i128) as usize
}

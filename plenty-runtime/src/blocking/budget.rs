//! A job spends the sum of its successful allocation requests. This bounds
//! realloc's transient two-buffer peak without guessing whether a system
//! allocation grows in place. Freed bytes remain spent until the callback ends.
//! Blocks have ordinary system ownership and can be dropped on another thread.
use std::cell::Cell;

thread_local! {
    static REMAINING: Cell<Option<usize>> = const { Cell::new(None) };
    static REFUSED: Cell<bool> = const { Cell::new(false) };
}

#[inline]
pub(crate) fn allocate(size: usize, alloc: impl FnOnce() -> *mut u8) -> *mut u8 {
    let Some(remaining) = REMAINING.get() else {
        return alloc();
    };
    let Some(next) = remaining.checked_sub(size) else {
        REFUSED.set(true);
        return std::ptr::null_mut();
    };
    REMAINING.set(Some(next));
    let block = alloc();
    if block.is_null() {
        REMAINING.set(REMAINING.get().map(|n| n + size));
    }
    block
}

pub(super) fn with<R>(limit: usize, work: impl FnOnce() -> R) -> (R, bool) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            REMAINING.set(None);
            REFUSED.set(false);
        }
    }
    assert!(REMAINING.get().is_none());
    let _reset = Reset;
    REMAINING.set(Some(limit));
    (work(), REFUSED.get())
}

/// The registry owns this explicit, size-checked completion snapshot. It has
/// its own output bound and survives the end of the worker invocation.
pub(super) fn output<R>(copy: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REMAINING.set(self.0);
        }
    }
    let _restore = Restore(REMAINING.replace(None));
    copy()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{Layout, alloc_zeroed, dealloc, realloc};
    use std::hint::black_box;

    #[test]
    fn growth_refusal_preserves_data_and_freed_bytes_remain_spent() {
        // Tests call the program's installed allocating path, including any
        // accounting wrapper, so a change that bypasses the route is detected.
        // black_box keeps optimized builds (CI's opt-level 1) from deleting an
        // unused allocation and folding its null check to false. Assertions
        // stay outside `with`: a panic there allocates its message against
        // the exhausted budget and deadlocks in the OOM hook.
        let layout = Layout::from_size_align(64, 8).unwrap();
        let ((first, growth, preserved, second), refused) = with(100, || unsafe {
            let first = black_box(alloc_zeroed(layout));
            if first.is_null() {
                return (false, false, 0, false);
            }
            first.write(31);
            let growth = black_box(realloc(first, layout, 96));
            if !growth.is_null() {
                dealloc(growth, Layout::from_size_align_unchecked(96, 8));
                return (true, true, 0, false);
            }
            let preserved = first.read();
            dealloc(first, layout);
            let second = black_box(alloc_zeroed(layout));
            if !second.is_null() {
                dealloc(second, layout);
            }
            (true, false, preserved, !second.is_null())
        });
        assert!(first, "first allocation fits the budget");
        assert!(!growth, "growth past the budget must be refused");
        assert_eq!(preserved, 31, "refused growth preserves the original");
        assert!(!second, "freed bytes remain spent");
        assert!(refused);
        let (block, refused) = with(64, || unsafe { black_box(alloc_zeroed(layout)) });
        assert!(!refused && !block.is_null());
        unsafe { dealloc(block, layout) };
    }
}

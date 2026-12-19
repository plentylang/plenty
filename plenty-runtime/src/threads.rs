//! Joinable native threads with caller-owned, pinned task storage.
//!
//! The compiler keeps arguments and result slots alive until join. There is no
//! Rust closure box or infallible allocation on the submission path. The OS owns
//! the thread stack; native creation reports resource exhaustion to the caller.
use std::ffi::c_void;

pub(crate) type Entry = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

#[cfg(unix)]
#[path = "threads/unix.rs"]
mod native;

#[cfg(windows)]
#[path = "threads/windows.rs"]
mod native;

#[cfg(not(any(unix, windows)))]
mod native {
    use super::*;

    pub(super) unsafe fn start(_: *mut usize) -> i32 {
        crate::fail("native threads are unsupported on this platform");
    }

    pub(super) unsafe fn join(_: *const usize) -> bool {
        crate::fail("native threads are unsupported on this platform");
    }
}

#[cfg(any(test, feature = "allocation-checks"))]
thread_local! {
    static STARTS_LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(any(test, feature = "allocation-checks"))]
pub(crate) fn fail_after(starts: Option<usize>) {
    STARTS_LEFT.set(starts);
}

/// Every native thread enters here, so each one can report a stack overflow.
unsafe extern "C" fn run(storage: *mut c_void) -> *mut c_void {
    // SAFETY: `plenty_thread_start` stored the entry before creating this
    // thread, and the parent does not touch that word again.
    let entry = unsafe { storage.cast::<Entry>().add(1).read() };
    // SAFETY: the entry receives the storage its creator paired it with.
    crate::stack_overflow::guarded(|| unsafe { entry(storage) })
}

/// Scoped language tasks reserve at least a word pair for the result.
/// The worker takes its context from there before writing any result.
#[cfg(feature = "scoped-alloc-spike")]
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_scoped_start(storage: *mut usize, entry: Entry) -> i32 {
    type Start = (Entry, crate::allocator::Allocator);
    const _: () = assert!(size_of::<Start>() <= 16);
    unsafe extern "C" fn selected(data: *mut c_void) -> *mut c_void {
        // SAFETY: the parent wrote this pair before starting the worker.
        let (entry, mut policy) = unsafe { data.byte_add(16).cast::<Start>().read() };
        crate::allocator::bindings::under_selection(&mut policy, || unsafe { entry(data) })
    }
    // SAFETY: the task frame reserves the result slot at byte 16 until
    // the adapter writes the result. Only a failed launch leaves it here.
    unsafe {
        let start = storage.byte_add(16).cast::<Start>();
        start.write((entry, crate::allocator::bindings::selection()));
        let status = plenty_thread_start(storage, selected);
        if status != 0 {
            std::ptr::drop_in_place(start)
        }
        status
    }
}

/// Start `entry(storage)` on a new thread. `storage` begins with two words
/// owned by the runtime: the thread id, then the entry for [`run`].
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_thread_start(storage: *mut usize, entry: Entry) -> i32 {
    // A worker could outlive the actor heap holding its task storage.
    if crate::actor_heap::running() {
        crate::fail("std.actor: a handler cannot start a thread");
    }
    #[cfg(any(test, feature = "allocation-checks"))]
    if STARTS_LEFT.with(|left| match left.get() {
        Some(0) => true,
        Some(n) => {
            left.set(Some(n - 1));
            false
        }
        None => false,
    }) {
        return 11; // Stable injected failure; callers test only for nonzero.
    }
    // SAFETY: generated code provides pinned, initialized task storage and a
    // matching C entry adapter. Only the parent accesses the thread-id word;
    // the worker owns its argument/result slots until native join completes.
    unsafe {
        storage.cast::<Entry>().add(1).write(entry);
        native::start(storage)
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_thread_join(storage: *const usize) {
    // SAFETY: exactly one parent joins this successfully started native thread.
    // The task cannot escape, self-join, be detached, or be canceled from Plenty.
    let joined = unsafe { native::join(storage) };
    if !joined {
        // Returning would permit the caller to reclaim storage still used by a
        // worker. This indicates a compiler/runtime contract violation.
        crate::fail("native thread join contract violated");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[repr(C)]
    struct Task {
        thread: usize,
        entry: usize,
        arrivals: *const AtomicUsize,
        result: usize,
    }

    unsafe extern "C" fn work(data: *mut c_void) -> *mut c_void {
        // SAFETY: the test pins each Task until its join completes. The parent
        // touches only the disjoint thread word before joining.
        unsafe {
            let task = data.cast::<Task>();
            let arrivals = &*(*task).arrivals;
            arrivals.fetch_add(1, Ordering::Release);
            while arrivals.load(Ordering::Acquire) < 2 {
                std::thread::yield_now();
            }
            (*task).result = 42;
        }
        std::ptr::null_mut()
    }

    #[test]
    fn native_workers_overlap_and_publish_results_at_join() {
        let arrivals = AtomicUsize::new(0);
        let mut a = Task {
            thread: 0,
            entry: 0,
            arrivals: &arrivals,
            result: 0,
        };
        let mut b = Task {
            thread: 0,
            entry: 0,
            arrivals: &arrivals,
            result: 0,
        };
        // SAFETY: both tasks remain at these addresses until both workers join.
        unsafe {
            assert_eq!(plenty_thread_start((&raw mut a).cast(), work), 0);
            assert_eq!(plenty_thread_start((&raw mut b).cast(), work), 0);
            plenty_thread_join((&raw const a).cast());
            plenty_thread_join((&raw const b).cast());
        }
        assert_eq!((a.result, b.result), (42, 42));
    }

    #[test]
    fn start_failure_never_runs_or_consumes_the_job() {
        let arrivals = AtomicUsize::new(0);
        let mut task = Task {
            thread: 0,
            entry: 0,
            arrivals: &arrivals,
            result: 99,
        };
        fail_after(Some(0));
        // SAFETY: failure injection prevents entry; storage is nevertheless valid.
        let status = unsafe { plenty_thread_start((&raw mut task).cast(), work) };
        fail_after(None);
        assert_eq!(status, 11);
        assert_eq!(task.result, 99);
        assert_eq!(arrivals.load(Ordering::Relaxed), 0);
    }
}

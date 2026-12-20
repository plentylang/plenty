//! Standalone tests for the real synchronization backends while unrelated
//! runtime modules are still being ported. Run via platform-tests/Cargo.toml.
#[path = "../src/mutex.rs"]
mod mutex;
#[path = "../src/threads.rs"]
mod threads;
#[path = "../src/time.rs"]
mod time;

fn fail(message: &str) -> ! {
    panic!("{message}")
}

// These are unrelated runtime policy hooks, not synchronization substitutes.
mod actor_heap {
    pub(crate) fn running() -> bool {
        false
    }
}

mod stack_overflow {
    pub(crate) fn guarded<T>(entry: impl FnOnce() -> T) -> T {
        entry()
    }
}

// Keep the scoped start record two words wide. The full runtime tests cover
// allocator selection and handle release, which need the real allocator.
mod allocator {
    pub(crate) struct Allocator {
        _word: usize,
    }

    pub(crate) mod bindings {
        use super::Allocator;

        pub(crate) fn selection() -> Allocator {
            Allocator { _word: 0 }
        }

        pub(crate) fn under_selection<R>(_: &mut Allocator, work: impl FnOnce() -> R) -> R {
            work()
        }
    }
}

#[test]
fn scoped_worker_reuses_the_start_record_for_its_result() {
    use std::ffi::c_void;

    unsafe extern "C" fn work(data: *mut c_void) -> *mut c_void {
        // SAFETY: the worker owns the two result words until join.
        unsafe { data.byte_add(16).cast::<[u64; 2]>().write([42, 43]) };
        std::ptr::null_mut()
    }

    let mut task = [0u64; 4];
    let storage = task.as_mut_ptr().cast::<usize>();
    // SAFETY: 16 header bytes and 16 result bytes stay pinned through join.
    unsafe {
        assert_eq!(threads::plenty_scoped_start(storage, work), 0);
        threads::plenty_thread_join(storage);
    }
    assert_eq!(task[2..], [42, 43]);
}

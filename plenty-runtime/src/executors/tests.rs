use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

static NUMBER: Type = Type {
    kind: b'4',
    affine: false,
    reflexive: true,
    inline_range: false,
    inline_bytes: 0,
    key: None,
    value: None,
    name: "i64",
    variants: &[],
    drop: None,
    wrapper: None,
    plan: None,
    redacted: false,
    transparent: false,
    keyed: 0,
    decimal_key: false,
    debug: None,
    display: None,
    selected_debug: None,
    compare: None,
    replaces_equality: false,
    ownerless: false,
    quantity: None,
    finite: None,
    destroy: None,
    array: None,
};

unsafe extern "C" fn square(input: *const u128, out: *mut u128, _: *const u128) {
    unsafe {
        out.write(*input * *input);
    }
}

// Miri cannot call pthread_create. Source integration tests also exercise these
// native lifecycle paths; the cell/ring tests below can run under Miri.
#[test]
#[cfg(not(miri))]
fn reuses_workers_and_preserves_results_after_shutdown() {
    let pool = create(3, 2).unwrap();
    let mut jobs = Vec::new();
    unsafe {
        for value in 0..100 {
            jobs.push(submit(pool, value, &NUMBER, &NUMBER, square, false).unwrap());
        }
        shutdown(pool, false);
        plenty_release(pool.cast());
        for (value, job) in jobs.into_iter().enumerate() {
            let mut output = 0;
            result(job, &mut output);
            assert_eq!(output, (value * value) as u128);
            plenty_release(job.cast());
        }
    }
}

#[test]
#[cfg(not(miri))]
fn partial_native_start_failure_joins_the_started_prefix() {
    for limit in 0..3 {
        threads::fail_after(Some(limit));
        assert_eq!(
            create(3, 2).unwrap_err(),
            aggregates::wrap(aggregates::wrap(11, 0), 1)
        );
        threads::fail_after(None);
    }
    assert_eq!(
        create(usize::MAX, 1).unwrap_err(),
        aggregates::wrap(aggregates::wrap(0, 1), 0)
    );
}

struct Gate {
    started: AtomicBool,
    open: AtomicBool,
}

#[test]
#[cfg(not(miri))]
fn canceled_job_destructors_have_independent_caller_contexts() {
    static CLEAN: AtomicBool = AtomicBool::new(true);
    static DROPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static SITE: crate::Site = crate::Site {
        line: 1,
        column: 1,
        file: 0,
        caller: 0,
    };
    unsafe extern "C" fn tail_destructor(_: *mut u128) {
        DROPS.fetch_add(1, Ordering::Relaxed);
        CLEAN.fetch_and(
            crate::plenty_caller_enter(std::ptr::null()).is_null(),
            Ordering::Relaxed,
        );
        // Model the site left behind when a captured destructor tail-calls std.
        crate::plenty_caller_enter(&SITE);
    }
    static CAPTURE: Type = Type {
        kind: b'C',
        affine: true,
        reflexive: false,
        inline_range: false,
        inline_bytes: 16,
        key: None,
        value: None,
        name: "capture",
        variants: &[],
        drop: Some(tail_destructor),
        wrapper: None,
        plan: None,
        redacted: false,
        transparent: false,
        keyed: 0,
        decimal_key: false,
        debug: None,
        display: None,
        selected_debug: None,
        compare: None,
        replaces_equality: false,
        ownerless: false,
        quantity: None,
        finite: None,
        destroy: None,
        array: None,
    };
    let gate = Gate {
        started: AtomicBool::new(false),
        open: AtomicBool::new(false),
    };
    unsafe {
        let pool = create(1, 2).unwrap();
        let running = submit(
            pool,
            &gate as *const Gate as u128,
            &NUMBER,
            &NUMBER,
            gated,
            false,
        )
        .unwrap();
        while !gate.started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let state = [1u128];
        for _ in 0..2 {
            let canceled = submit(
                pool,
                state.as_ptr() as u128,
                &CAPTURE,
                &NUMBER,
                square,
                false,
            )
            .unwrap();
            assert!(cancel(canceled));
            plenty_release(canceled.cast());
        }
        gate.open.store(true, Ordering::Release);
        shutdown(pool, false);
        plenty_release(running.cast());
        plenty_release(pool.cast());
    }
    assert_eq!(DROPS.load(Ordering::Relaxed), 2);
    assert!(
        CLEAN.load(Ordering::Relaxed),
        "a canceled job inherited its predecessor's destructor caller"
    );
}
unsafe extern "C" fn gated(input: *const u128, out: *mut u128, _: *const u128) {
    unsafe {
        let gate = &*(*input as *const Gate);
        gate.started.store(true, Ordering::Release);
        while !gate.open.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        out.write(42);
    }
}

#[test]
#[cfg(not(miri))]
fn bounded_submission_cancellation_and_closed_recovery() {
    let gate = Gate {
        started: AtomicBool::new(false),
        open: AtomicBool::new(false),
    };
    unsafe {
        let pool = create(1, 1).unwrap();
        let first = submit(
            pool,
            &gate as *const Gate as u128,
            &NUMBER,
            &NUMBER,
            gated,
            false,
        )
        .unwrap();
        while !gate.started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        assert!(!cancel(first));
        assert!(!done(first));
        let second = submit(pool, 9, &NUMBER, &NUMBER, square, true).unwrap();
        assert_eq!(
            submit(pool, 7, &NUMBER, &NUMBER, square, true).unwrap_err(),
            0
        );
        assert!(cancel(second));
        assert!(cancel(second));
        assert!(done(second));
        let mut output = 0;
        result(second, &mut output);
        assert_eq!(output, aggregates::wrap(0, 1));
        plenty_release(second.cast());
        gate.open.store(true, Ordering::Release);
        shutdown(pool, false);
        assert_eq!(
            submit(pool, 7, &NUMBER, &NUMBER, square, true).unwrap_err(),
            1
        );
        result(first, &mut output);
        assert_eq!(output, 42);
        plenty_release(first.cast());
        plenty_release(pool.cast());
    }
}

#[test]
fn cell_moves_inline_result_before_releasing_storage() {
    static RANGE: Type = Type {
        kind: b'R',
        affine: false,
        reflexive: true,
        inline_range: true,
        inline_bytes: 32,
        key: Some(&NUMBER),
        value: None,
        name: "range",
        variants: &[],
        drop: None,
        wrapper: None,
        plan: None,
        redacted: false,
        transparent: false,
        keyed: 0,
        decimal_key: false,
        debug: None,
        display: None,
        selected_debug: None,
        compare: None,
        replaces_equality: false,
        ownerless: false,
        quantity: None,
        finite: None,
        destroy: None,
        array: None,
    };
    unsafe {
        let words = 1 + RANGE.slot_words();
        let job = memory::try_allocate::<Job, u128>(words).unwrap();
        job.write(Job {
            header: Header::new(destroy_job),
            input: &NUMBER,
            output: &RANGE,
            entry: square,
            shared: std::ptr::null(),
            selection: crate::allocator::Allocator::system(),
            data: job.add(1).cast(),
            words,
            state: Mutex::new(State::new(Phase::Ready)),
            completed: Condvar::new(),
        });
        let range = ranges::Range::new(3, 9, 1, true);
        ranges::store(
            (*job).data.add(1),
            &range as *const ranges::Range as u128,
            &RANGE,
        );
        let mut output = [0u128; 3];
        result(job, output.as_mut_ptr());
        plenty_release(job.cast());
        assert_eq!((*(output[0] as *const ranges::Range)).start, 3);
        assert_eq!(output[0], output.as_ptr().add(1) as u128);
    }
}

#[test]
fn timed_wait_preserves_pending_cancelled_and_completed_futures() {
    unsafe {
        let words = 2;
        let job = memory::try_allocate::<Job, u128>(words).unwrap();
        job.write(Job {
            header: Header::new(destroy_job),
            input: &NUMBER,
            output: &NUMBER,
            entry: square,
            shared: std::ptr::null(),
            selection: crate::allocator::Allocator::system(),
            data: job.add(1).cast(),
            words,
            state: Mutex::new(State::new(Phase::Pending)),
            completed: Condvar::new(),
        });
        (*job).data.write(7);
        assert!(!wait_timeout(job, 0));
        assert!(!wait_timeout(job, 1));
        assert!(!done(job));
        assert!(cancel(job));
        assert!(wait_timeout(job, 0));
        assert!(wait_timeout(job, u64::MAX));
        let mut out = 0;
        result(job, &mut out);
        assert_eq!(out, aggregates::wrap(0, 1));
        plenty_release(job.cast());

        let job = memory::try_allocate::<Job, u128>(words).unwrap();
        job.write(Job {
            header: Header::new(destroy_job),
            input: &NUMBER,
            output: &NUMBER,
            entry: square,
            shared: std::ptr::null(),
            selection: crate::allocator::Allocator::system(),
            data: job.add(1).cast(),
            words,
            state: Mutex::new(State::new(Phase::Running)),
            completed: Condvar::new(),
        });
        assert!(!wait_timeout(job, 0));
        let address = job.expose_provenance();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let job = std::ptr::with_exposed_provenance_mut::<Job>(address);
                (*job).data.add(1).write(42);
                lock(&(*job).state).complete(Phase::Ready);
                (*job).completed.notify_all();
            });
            assert!(wait_timeout(job, u64::MAX));
            assert!(wait_timeout(job, 0));
            result(job, &mut out);
            assert_eq!(out, 42);
        });
        plenty_release(job.cast());
    }
}

#[test]
fn ring_and_cells_synchronize_competing_workers() {
    // Rust-owned native test threads also work in Miri. They run the very same
    // scheduler entry as pthread workers; only startup/join differ.
    let pool = allocate_pool(2, 1).unwrap();
    unsafe {
        for i in 0..2 {
            (*pool).workers.add(i).write(Worker {
                thread: 0,
                entry: 0,
                pool,
            });
        }
        let address = pool.expose_provenance();
        std::thread::scope(|scope| {
            for i in 0..2 {
                scope.spawn(move || {
                    let pool = std::ptr::with_exposed_provenance_mut::<Pool>(address);
                    run_worker((*pool).workers.add(i).cast());
                });
            }
            let mut jobs = Vec::new();
            for n in 0..24 {
                let job = submit(pool, n, &NUMBER, &NUMBER, square, false).unwrap();
                if n % 3 == 0 {
                    plenty_release(job.cast());
                } else {
                    jobs.push((n, job));
                }
            }
            for (n, job) in jobs {
                let mut out = 0;
                result(job, &mut out);
                assert_eq!(out, n * n);
                plenty_release(job.cast());
            }
            lock(&(*pool).queue).closed = true;
            (*pool).readable.notify_all();
        });
        (*pool).joined = true;
        plenty_release(pool.cast());
    }
}

#[test]
fn pair_jobs_relocate_both_inline_captures_and_result() {
    static RANGE: Type = Type {
        kind: b'R',
        affine: false,
        reflexive: true,
        inline_range: true,
        inline_bytes: 32,
        key: Some(&NUMBER),
        value: None,
        name: "range",
        variants: &[],
        drop: None,
        wrapper: None,
        plan: None,
        redacted: false,
        transparent: false,
        keyed: 0,
        decimal_key: false,
        debug: None,
        display: None,
        selected_debug: None,
        compare: None,
        replaces_equality: false,
        ownerless: false,
        quantity: None,
        finite: None,
        destroy: None,
        array: None,
    };
    static PAIR: Type = Type {
        kind: b'H',
        affine: true,
        reflexive: false,
        inline_range: false,
        inline_bytes: 112,
        key: None,
        value: None,
        name: "pair",
        variants: &[aggregates::Variant {
            name: "captures",
            fields: &[&RANGE, &RANGE],
        }],
        drop: None,
        wrapper: None,
        plan: None,
        redacted: false,
        transparent: false,
        keyed: 0,
        decimal_key: false,
        debug: None,
        display: None,
        selected_debug: None,
        compare: None,
        replaces_equality: false,
        ownerless: false,
        quantity: None,
        finite: None,
        destroy: None,
        array: None,
    };
    unsafe extern "C" fn combine(input: *const u128, out: *mut u128, _: *const u128) {
        unsafe {
            let environment = *input as *const u128;
            let mut left = *(*environment.add(1) as *const ranges::Range);
            let right = *(*environment.add(4) as *const ranges::Range);
            left.start += right.start;
            ranges::store(out, &left as *const ranges::Range as u128, &RANGE);
        }
    }
    let pool = allocate_pool(1, 1).unwrap();
    unsafe {
        (*pool).workers.write(Worker {
            thread: 0,
            entry: 0,
            pool,
        });
        let address = pool.expose_provenance();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let pool = std::ptr::with_exposed_provenance_mut::<Pool>(address);
                run_worker((*pool).workers.cast());
            });
            let left = ranges::Range::new(3, 9, 1, true);
            let right = ranges::Range::new(4, 10, 1, true);
            let job = submit_pair(
                pool,
                [
                    &left as *const ranges::Range as u128,
                    &right as *const ranges::Range as u128,
                ],
                &PAIR,
                &RANGE,
                combine,
            )
            .unwrap();
            let mut output = [0u128; 3];
            result(job, output.as_mut_ptr());
            plenty_release(job.cast());
            assert_eq!(output[0], output.as_ptr().add(1) as u128);
            assert_eq!((*(output[0] as *const ranges::Range)).start, 7);
            assert_eq!(left.start, 3);
            assert_eq!(right.start, 4);
            lock(&(*pool).queue).closed = true;
            (*pool).readable.notify_all();
        });
        (*pool).joined = true;
        plenty_release(pool.cast());
    }
}

#[test]
#[cfg(not(miri))]
fn cancel_shutdown_skips_queued_jobs_but_waits_for_running_work() {
    let gate = Gate {
        started: AtomicBool::new(false),
        open: AtomicBool::new(false),
    };
    unsafe {
        let pool = create(1, 1).unwrap();
        let first = submit(
            pool,
            &gate as *const Gate as u128,
            &NUMBER,
            &NUMBER,
            gated,
            false,
        )
        .unwrap();
        while !gate.started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let queued = submit(pool, 7, &NUMBER, &NUMBER, square, false).unwrap();
        let queue_address = std::ptr::addr_of!((*pool).queue).expose_provenance();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let queue = &*std::ptr::with_exposed_provenance::<Mutex<Queue>>(queue_address);
                while !lock(queue).closed {
                    std::thread::yield_now();
                }
                gate.open.store(true, Ordering::Release);
            });
            shutdown(pool, true);
        });
        let mut out = 0;
        result(first, &mut out);
        assert_eq!(out, 42);
        result(queued, &mut out);
        assert_eq!(out, aggregates::wrap(0, 1));
        plenty_release(first.cast());
        plenty_release(queued.cast());
        plenty_release(pool.cast());
    }
}

#[test]
#[cfg(not(miri))]
fn cancel_pending_skips_queued_jobs_and_keeps_accepting() {
    let gate = Gate {
        started: AtomicBool::new(false),
        open: AtomicBool::new(false),
    };
    unsafe {
        let pool = create(1, 2).unwrap();
        let first = submit(
            pool,
            &gate as *const Gate as u128,
            &NUMBER,
            &NUMBER,
            gated,
            false,
        )
        .unwrap();
        while !gate.started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let queued = submit(pool, 7, &NUMBER, &NUMBER, square, false).unwrap();
        let full = submit(pool, 8, &NUMBER, &NUMBER, square, false).unwrap();
        assert_eq!(
            submit(pool, 9, &NUMBER, &NUMBER, square, true).err(),
            Some(0)
        );
        cancel_pending(pool);
        assert!(done(queued) && done(full));
        // Cancelling frees the queue slots while the worker is still busy.
        let later = submit(pool, 5, &NUMBER, &NUMBER, square, true).unwrap();
        let last = submit(pool, 6, &NUMBER, &NUMBER, square, true).unwrap();
        gate.open.store(true, Ordering::Release);
        let mut out = 0;
        result(first, &mut out);
        assert_eq!(out, 42);
        for cancelled in [queued, full] {
            result(cancelled, &mut out);
            assert_eq!(out, aggregates::wrap(0, 1));
        }
        result(later, &mut out);
        assert_eq!(out, 25);
        result(last, &mut out);
        assert_eq!(out, 36);
        shutdown(pool, false);
        for job in [first, queued, full, later, last] {
            plenty_release(job.cast());
        }
        plenty_release(pool.cast());
    }
}

#[test]
#[cfg(not(miri))]
fn submitter_outlives_its_owner_and_reports_shutdown() {
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    unsafe extern "C" fn count(_: *const u128, _: *mut u128, _: *const u128) {
        RUNS.fetch_add(1, Ordering::Relaxed);
    }
    static UNIT: Type = Type {
        kind: b'u',
        name: "()",
        ..NUMBER
    };
    let pool = create(2, 4).unwrap();
    unsafe {
        let handle = submitter(pool);
        for value in 0..3 {
            submit_detached(pool_of(handle), value, &NUMBER, &UNIT, count).unwrap();
        }
        // The owner's drop shuts down and drains, but keeps the allocation
        // while the handle lives.
        plenty_release(pool.cast());
        assert_eq!(RUNS.load(Ordering::Relaxed), 3);
        let closed = submit_detached(pool_of(handle), 9, &NUMBER, &UNIT, count).unwrap_err();
        assert_eq!(closed, 1, "Shutdown");
        plenty_release(handle);
    }
}

#[test]
fn wait_any_covers_registration_races_and_detaches_every_link() {
    unsafe fn pending() -> *mut Job {
        unsafe {
            let job = memory::try_allocate::<Job, u128>(2).unwrap();
            job.write(Job {
                header: Header::new(destroy_job),
                input: &NUMBER,
                output: &NUMBER,
                entry: square,
                shared: std::ptr::null(),
                selection: crate::allocator::Allocator::system(),
                data: job.add(1).cast(),
                words: 2,
                state: Mutex::new(State::new(Phase::Pending)),
                completed: Condvar::new(),
            });
            (*job).data.write(7);
            job
        }
    }
    unsafe {
        let first = pending();
        let second = pending();
        let jobs = [first, second];
        let detached = || {
            for job in jobs {
                assert!(lock(&(*job).state).unregistered());
            }
        };
        // Timeout leaves the same jobs available for a second wait.
        wait_any::run(jobs.into_iter(), 0);
        detached();
        // Cancel the first while the second is being registered. The cloned
        // iterator used to detach the prefix must yield the same jobs.
        let fired = std::cell::Cell::new(false);
        wait_any::run(
            jobs.into_iter().inspect(|&job| {
                if job == second && !fired.replace(true) {
                    assert!(!lock(&(*first).state).unregistered());
                    assert!(cancel(first));
                }
            }),
            u64::MAX,
        );
        detached();
        // An already-cancelled later job must undo the first registration.
        wait_any::run([second, first].into_iter(), u64::MAX);
        detached();
        assert!(cancel(second));
        for job in jobs {
            plenty_release(job.cast());
        }

        // Wait until both slots have registered before publishing a result
        // into the second one. There is no timer to wake a missed notification.
        let first = pending();
        let second = pending();
        let address = second.expose_provenance();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let job = std::ptr::with_exposed_provenance_mut::<Job>(address);
                while lock(&(*job).state).unregistered() {
                    std::thread::yield_now();
                }
                (*job).data.add(1).write(42);
                lock(&(*job).state).complete(Phase::Ready);
            });
            wait_any::run([first, second].into_iter(), u64::MAX);
        });
        assert!(lock(&(*first).state).unregistered());
        assert!(lock(&(*second).state).unregistered());
        assert!(cancel(first));
        assert_eq!(take_result(second), Some(42));
        plenty_release(first.cast());
        plenty_release(second.cast());
    }
}

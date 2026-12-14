use super::super::registry::{JobId, Registry};
use super::*;
use std::sync::Barrier;

unsafe extern "C" fn echo(frame: *mut c_void, _: usize) {
    let mut len = 0;
    let input = unsafe { plenty_blocking_input(frame, &raw mut len) };
    unsafe { plenty_blocking_publish(frame, 0, input, len) };
}

struct Gate {
    started: Barrier,
    finish: Barrier,
}

unsafe extern "C" fn blocked(frame: *mut c_void, gate: usize) {
    let gate = unsafe { &*(gate as *const Gate) };
    gate.started.wait();
    gate.finish.wait();
    unsafe { echo(frame, 0) };
}

fn open(workers: i64, jobs: i64) -> (u64, u64) {
    let p = plenty_blocking_open(workers, jobs, 16, 16, 4096);
    assert!(p > 0, "open returned {p}");
    let a = plenty_blocking_attach(p as u64);
    assert!(a > 0);
    (p as u64, a as u64)
}

fn close(p: u64, a: u64) {
    assert_eq!(plenty_blocking_detach(p, a), 0);
    assert_eq!(plenty_blocking_drop(p), 0);
    assert_eq!(plenty_blocking_abandon(p, a, 3, 7, 1, 1), -3);
}

fn submit(p: u64, a: u64, work: Entry, arg: usize, storage: &[u8]) -> i64 {
    unsafe {
        plenty_blocking_submit(
            p,
            a,
            3,
            7,
            0,
            -1,
            work,
            arg,
            1,
            0,
            u64::MAX,
            storage.as_ptr(),
            storage.len(),
            1,
        )
    }
}

fn wait_notice(p: u64, a: u64) -> i64 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let notice = plenty_blocking_notice(p, a, 0);
        if notice != 0 {
            return notice;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn abandoned_worker_occupies_capacity_until_join_and_stale_handle_is_safe() {
    let (p, a) = open(1, 1);
    let bytes = b"xyz".to_vec();
    let gate = Gate {
        started: Barrier::new(2),
        finish: Barrier::new(2),
    };
    let job = submit(p, a, blocked, (&raw const gate) as usize, &bytes);
    assert!(job > 0);
    gate.started.wait();
    assert_eq!(plenty_blocking_retire(p, a, 3, 7), 0);
    assert_eq!(submit(p, a, echo, 0, &bytes), -2);
    assert_eq!(plenty_blocking_peek(p, a, 3, 8, job as u64, 1), -3);
    assert_eq!(plenty_blocking_close(p, 0), 0);
    let token = Cancel::new().unwrap();
    assert_eq!(
        unsafe { plenty_blocking_wait(p, crate::time::monotonic(), token.0.as_ptr()) },
        -4
    );
    gate.finish.wait();
    assert_eq!(
        unsafe { plenty_blocking_wait(p, u64::MAX, token.0.as_ptr()) },
        0
    );
    assert_eq!(plenty_blocking_notice(p, a, 0), 0);
    close(p, a);
}

#[test]
fn completed_bytes_wait_for_their_incarnation_and_format_and_survive_owner_drop() {
    let (p, a) = open(1, 1);
    let input = b"hello".to_vec();
    let id = submit(p, a, echo, 0, &input);
    assert!(id > 0);
    drop(input);
    assert_eq!(wait_notice(p, a), id);
    assert_eq!(plenty_blocking_notice(p, a, 0), 0);
    assert_eq!(plenty_blocking_has_mail(p, a, 3, 7), 1);
    assert_eq!(plenty_blocking_mail(p, a, 3, 7), id);
    assert_eq!(plenty_blocking_mail(p, a, 3, 7), 0);
    let mut out = [0; 5];
    assert_eq!(submit(p, a, echo, 0, &out), -2);
    assert_eq!(plenty_blocking_peek(p, a, 3, 7, id as u64, 2), -3);
    assert_eq!(plenty_blocking_peek(p, a, 3, 8, id as u64, 1), -3);
    assert_eq!(plenty_blocking_drop(p), 0);
    assert_eq!(
        unsafe { plenty_blocking_take(p, a, 3, 7, id as u64, 1, out.as_mut_ptr(), out.len(), 1) },
        1
    );
    assert_eq!(&out, b"hello");
    assert_eq!(plenty_blocking_abandon(p, a, 3, 7, id as u64, 1), -3);
    assert_eq!(plenty_blocking_detach(p, a), 0);
    assert_eq!(plenty_blocking_drop(p), -3);
}

#[test]
fn partial_native_thread_startup_rolls_back() {
    crate::threads::fail_after(Some(1));
    let status = plenty_blocking_open(2, 2, 4, 4, 128);
    crate::threads::fail_after(None);
    assert_eq!(status, -10);
    let (p, a) = open(1, 1);
    close(p, a);
}

fn one_slot_registry() -> (Registry, Owner) {
    let limits = Limits {
        workers: 1,
        jobs: 1,
        input: 8,
        output: 8,
        scratch: Some(128),
    };
    let registry = Registry::new(limits).unwrap();
    let owner = Owner {
        attachment: 3,
        actor: 8,
        incarnation: 13,
    };
    (registry, owner)
}

fn enqueue(registry: &mut Registry, owner: Owner, deadline: u64) -> JobId {
    let now = deadline - 5;
    let index = registry.prepare(owner, deadline, now).unwrap();
    registry
        .commit(
            index,
            Ok(Submission {
                call: Call {
                    entry: echo,
                    worker: 0,
                    input: Vec::new(),
                },
                token: Cancel::new().unwrap(),
                route: Route {
                    owner,
                    home: 0,
                    wake: None,
                },
                format: 1,
                deadline,
            }),
            now,
        )
        .unwrap()
}

#[test]
fn expired_queued_job_never_runs_and_publication_compares_its_own_clock() {
    let (mut registry, owner) = one_slot_registry();
    let id = enqueue(&mut registry, owner, 10);
    assert!(registry.start(10).is_none());
    assert_eq!(registry.expire(11), (None, true));
    assert!(matches!(
        registry.begin_take(owner, id, 1),
        Ok(Some(Err(Error::TimedOut)))
    ));
    registry.end_take(id);
    let id = enqueue(&mut registry, owner, 10);
    let _run = registry.start(9).unwrap();
    registry.finish(id, Ok(Payload::Success(Vec::new())), 10);
    assert!(matches!(
        registry.begin_take(owner, id, 1),
        Ok(Some(Err(Error::TimedOut)))
    ));
    registry.end_take(id);
    let id = enqueue(&mut registry, owner, 10);
    let _run = registry.start(9).unwrap();
    registry.finish(id, Ok(Payload::Success(Vec::new())), 9);
    assert_eq!(registry.expire(10), (None, false));
    assert!(matches!(
        registry.begin_take(owner, id, 1),
        Ok(Some(Ok(Payload::Success(_))))
    ));
}

#[test]
fn timed_out_slot_waits_for_worker_and_result_claim_before_reuse() {
    for worker_first in [true, false] {
        let (mut registry, owner) = one_slot_registry();
        let old = enqueue(&mut registry, owner, 10);
        let run = registry.start(9).unwrap();
        registry.expire(10);
        assert!(matches!(
            registry.begin_take(owner, old, 1),
            Ok(Some(Err(Error::TimedOut)))
        ));
        let finish =
            |registry: &mut Registry| registry.finish(run.id, Ok(Payload::Success(Vec::new())), 11);
        if worker_first {
            finish(&mut registry);
        } else {
            registry.end_take(old);
        }
        // A retired owner cannot release either outstanding native pin.
        registry.retire(|o| o == owner);
        assert!(matches!(
            registry.prepare(owner, 20, 11),
            Err(Error::Capacity)
        ));
        if worker_first {
            registry.end_take(old);
        } else {
            finish(&mut registry);
        }

        let fresh = enqueue(&mut registry, owner, 20);
        assert_eq!(fresh.index, old.index);
        assert!(fresh.generation > old.generation);
        assert!(matches!(
            registry.locate(old.generation),
            Err(Error::InvalidJob)
        ));
        assert!(matches!(
            registry.abandon(owner, old, 1),
            Err(Error::InvalidJob)
        ));
        let replacement = registry.start(16).unwrap();
        registry.finish(replacement.id, Ok(Payload::Success(vec![42])), 17);
        assert!(matches!(
            registry.begin_take(owner, old, 1),
            Err(Error::InvalidJob)
        ));
        assert!(
            matches!(registry.begin_take(owner, fresh, 1), Ok(Some(Ok(Payload::Success(bytes)))) if bytes == [42])
        );
        registry.end_take(fresh);
    }
}

unsafe extern "C" fn read_file(frame: *mut c_void, missing: usize) {
    let path = if missing == 0 {
        concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")
    } else {
        concat!(env!("CARGO_MANIFEST_DIR"), "/missing-offload-test-fixture")
    };
    match crate::text_io::read_text(path) {
        Ok(text) => {
            unsafe {
                memory::plenty_release((text as *mut crate::strings::Text).cast());
            }
            unsafe {
                plenty_blocking_publish(frame, 0, std::ptr::null(), 0);
            }
        }
        Err(crate::text_io::Error::Allocation(_)) => unsafe {
            plenty_blocking_publish(frame, 2, std::ptr::null(), 0)
        },
        Err(crate::text_io::Error::System(_)) => unsafe { plenty_blocking_publish_error(frame, 1) },
        Err(_) => unreachable!(),
    }
}

#[test]
fn small_budgets_on_file_reads_do_not_abort() {
    const CHILD: &str = "PLENTY_OFFLOAD_FILE_BUDGET_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "blocking::api::tests::small_budgets_on_file_reads_do_not_abort",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(
            status.success(),
            "budget failure terminated the worker process: {status}"
        );
        return;
    }
    let mut outcomes = [false; 3];
    for scratch in [
        1, 8, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 65536,
    ] {
        let p = plenty_blocking_open(1, 1, 1, 8, scratch) as u64;
        let a = plenty_blocking_attach(p) as u64;
        for missing in [0, 1] {
            let job = submit(p, a, read_file, missing, &[]);
            assert_eq!(wait_notice(p, a), job);
            let result = plenty_blocking_peek(p, a, 3, 7, job as u64, 1);
            match result {
                -7 => outcomes[0] = true,
                1 if missing == 0 => outcomes[1] = true,
                2 if missing == 1 => outcomes[2] = true,
                other => panic!("file read result {other} at scratch={scratch}"),
            }
            assert_eq!(plenty_blocking_abandon(p, a, 3, 7, job as u64, 1), 0);
        }
        close(p, a);
    }
    assert!(outcomes.into_iter().all(|seen| seen));
}

#[test]
fn detached_selector_and_busy_home_receive_durable_independent_wakes() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let (p, a) = open(1, 2);
    let home = super::super::wake::create().unwrap();
    let selector = unsafe { OwnedFd::from_raw_fd(libc::epoll_create1(libc::EPOLL_CLOEXEC)) };
    let key = 0xffff_ffff_ffff_ffff;
    assert_eq!(
        plenty_blocking_watch(p, a, i64::from(selector.as_raw_fd()), key),
        0
    );
    for _ in 0..2 {
        let id = unsafe {
            plenty_blocking_submit(
                p,
                a,
                3,
                7,
                5,
                i64::from(home.as_raw_fd()),
                echo,
                0,
                1,
                0,
                u64::MAX,
                std::ptr::null(),
                0,
                1,
            )
        };
        assert!(id > 0);
    }
    let pool = pool::get(p).unwrap();
    let mut state = lock(&pool.state);
    while !state.jobs.drained() {
        state = pool.completed.wait(state).unwrap();
    }
    drop(state);
    let mut event = libc::epoll_event { events: 0, u64: 0 };
    assert_eq!(
        unsafe { libc::epoll_wait(selector.as_raw_fd(), &raw mut event, 1, 1000) },
        1
    );
    let observed = event.u64;
    assert_eq!(observed, key);
    let mut count = 0u64;
    assert_eq!(
        unsafe { libc::read(home.as_raw_fd(), (&raw mut count).cast(), 8) },
        8
    );
    assert_eq!(count, 2);
    assert_eq!(plenty_blocking_clear_fd(p), 0);
    assert_eq!(plenty_blocking_notice(p, a, 4), 0);
    assert!(plenty_blocking_notice(p, a, 5) > 0);
    assert!(plenty_blocking_notice(p, a, 5) > 0);
    assert_eq!(plenty_blocking_notice(p, a, 5), 0);
    close(p, a);
    assert_eq!(
        unsafe { libc::epoll_wait(selector.as_raw_fd(), &raw mut event, 1, 0) },
        0
    );
}

#[test]
fn repeated_pool_lifetimes_restore_process_threads_and_descriptors() {
    const CHILD: &str = "PLENTY_OFFLOAD_RESOURCE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","blocking::api::tests::repeated_pool_lifetimes_restore_process_threads_and_descriptors"])
            .env(CHILD,"1").status().unwrap();
        assert!(status.success());
        return;
    }
    let count = |path| std::fs::read_dir(path).unwrap().count();
    let cycle = || {
        let (p, a) = open(2, 2);
        let id = submit(p, a, echo, 0, b"release");
        assert_eq!(wait_notice(p, a), id);
        assert_eq!(plenty_blocking_abandon(p, a, 3, 7, id as u64, 1), 0);
        close(p, a);
    };
    cycle();
    let thread_ids = || {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .map(|task| task.unwrap().file_name())
            .collect::<std::collections::HashSet<_>>()
    };
    let threads = thread_ids();
    let fds = count("/proc/self/fd");
    for _ in 0..40 {
        cycle();
    }
    assert_eq!(count("/proc/self/fd"), fds);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !thread_ids().is_subset(&threads) && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(
        thread_ids().is_subset(&threads),
        "joined workers remained in the process"
    );
}

#[test]
fn retirement_invalidates_admission_paused_during_snapshot() {
    let (p, a) = open(1, 1);
    let pool = pool::get(p).unwrap();
    let owner = Owner {
        attachment: a,
        actor: 3,
        incarnation: 7,
    };
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let admission = scope.spawn(|| {
            admit(&pool, owner, u64::MAX, || {
                barrier.wait();
                barrier.wait();
                Ok(Submission {
                    call: Call {
                        entry: echo,
                        worker: 0,
                        input: copy(b"stale")?,
                    },
                    token: Cancel::new()?,
                    route: Route {
                        owner,
                        home: 0,
                        wake: None,
                    },
                    format: 1,
                    deadline: u64::MAX,
                })
            })
        });
        barrier.wait();
        assert_eq!(plenty_blocking_retire(p, a, 3, 7), 0);
        assert!(matches!(
            lock(&pool.state).jobs.prepare(
                Owner {
                    incarnation: 8,
                    ..owner
                },
                u64::MAX,
                0
            ),
            Err(Error::Capacity)
        ));
        barrier.wait();
        assert!(matches!(admission.join().unwrap(), Err(Error::InvalidJob)));
    });
    let accepted = submit(p, a, echo, 0, b"new");
    assert_eq!(wait_notice(p, a), accepted);
    close(p, a);
}

#[test]
fn monitor_times_out_a_running_job_without_releasing_its_slot() {
    let (p, a) = open(1, 1);
    let pool = pool::get(p).unwrap();
    let gate = Gate {
        started: Barrier::new(2),
        finish: Barrier::new(2),
    };
    let home = wake::create().unwrap();
    let fd = i64::from(home.as_raw_fd());
    let seen = plenty_blocking_home_epoch(fd);
    let job = unsafe {
        plenty_blocking_submit(
            p,
            a,
            3,
            7,
            0,
            fd,
            blocked,
            (&raw const gate) as usize,
            1,
            0,
            u64::MAX,
            std::ptr::null(),
            0,
            1,
        )
    };
    assert!(job > 0);
    gate.started.wait();
    {
        let mut state = lock(&pool.state);
        let id = state.jobs.locate(job as u64).unwrap();
        state.jobs.set_deadline(id, crate::time::monotonic());
        pool.changed();
    }
    assert_eq!(wait_notice(p, a), job);
    assert_ne!(plenty_blocking_home_epoch(fd), seen);
    assert_eq!(plenty_blocking_peek(p, a, 3, 7, job as u64, 1), -4);
    assert_eq!(
        unsafe { plenty_blocking_take(p, a, 3, 7, job as u64, 1, std::ptr::null_mut(), 0, 1) },
        -4
    );
    assert_eq!(submit(p, a, echo, 0, &[]), -2);
    gate.finish.wait();
    assert_eq!(plenty_blocking_close(p, 0), 0);
    let token = Cancel::new().unwrap();
    assert_eq!(
        unsafe { plenty_blocking_wait(p, u64::MAX, token.0.as_ptr()) },
        0
    );
    assert_eq!(plenty_blocking_notice(p, a, 0), 0);
    close(p, a);
}

#[test]
fn reusing_a_low_slot_does_not_starve_older_ready_messages() {
    let (p, a) = open(1, 2);
    let pool = pool::get(p).unwrap();
    let drained = || {
        let mut state = lock(&pool.state);
        while !state.jobs.drained() {
            state = pool.completed.wait(state).unwrap();
        }
    };
    let first = submit(p, a, echo, 0, &[]);
    let second = submit(p, a, echo, 0, &[]);
    drained();
    assert_eq!(plenty_blocking_notice(p, a, 0), first);
    assert_eq!(plenty_blocking_mail(p, a, 3, 7), first);
    assert_eq!(plenty_blocking_abandon(p, a, 3, 7, first as u64, 1), 0);
    let third = submit(p, a, echo, 0, &[]);
    drained();
    assert_eq!(plenty_blocking_notice(p, a, 0), second);
    assert_eq!(plenty_blocking_notice(p, a, 0), third);
    assert_eq!(plenty_blocking_mail(p, a, 3, 7), second);
    assert_eq!(plenty_blocking_mail(p, a, 3, 7), third);
    close(p, a);
}

#[cfg(feature = "allocation-checks")]
#[test]
fn refused_snapshot_and_completion_allocations_leave_capacity_reusable() {
    unsafe extern "C" fn fail_output(frame: *mut c_void, _: usize) {
        crate::accounting::fail_after(Some(0));
        unsafe { plenty_blocking_publish_error(frame, 42) };
        crate::accounting::fail_after(None);
    }
    let (p, a) = open(1, 1);
    let bytes = b"original input";
    for successes in [0, 1] {
        crate::accounting::fail_after(Some(successes));
        let status = submit(p, a, echo, 0, bytes);
        crate::accounting::fail_after(None);
        assert_eq!(status, -7);
        assert_eq!(plenty_blocking_notice(p, a, 0), 0);
    }
    let id = submit(p, a, fail_output, 0, bytes);
    assert_eq!(wait_notice(p, a), id);
    assert_eq!(plenty_blocking_peek(p, a, 3, 7, id as u64, 1), -7);
    assert_eq!(plenty_blocking_abandon(p, a, 3, 7, id as u64, 1), 0);
    let next = submit(p, a, echo, 0, bytes);
    assert!(next > id);
    assert_eq!(wait_notice(p, a), next);
    let mut result = [0u8; 14];
    assert_eq!(
        unsafe {
            plenty_blocking_take(
                p,
                a,
                3,
                7,
                next as u64,
                1,
                result.as_mut_ptr(),
                result.len(),
                1,
            )
        },
        1
    );
    assert_eq!(&result[..], bytes);
    close(p, a);
}

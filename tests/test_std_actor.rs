//! `std.actor`: supervised actors with per-actor heaps. See
//! book/src/design/stdlib/actor.md.
mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn blocking_worker_rejects_dns_helper_outside_its_budget() {
    let source = include_str!("fixtures/actor/blocking_pool/main.plenty")
        .replace("import std.actor\n", "import std.actor\nimport std.net\n")
        .replace(
            "    if token.is_cancelled()",
            "    drop(std.net.start_lookup(\"localhost\", 80u16))\n    if token.is_cancelled()",
        );
    let diagnostic = support::check_file_error(&source);
    assert!(
        diagnostic.contains("Net(Resolve)")
            && diagnostic.contains("blocking-job allocation contract"),
        "{diagnostic}"
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn blocking_jobs_deliver_typed_results_under_a_worker_allocation_limit() {
    let source = include_str!("fixtures/actor/blocking_pool/main.plenty");
    let (dir, executable) = support::build_file(source);
    std::fs::write(dir.path().join("blocking-job-input.txt"), vec![b'x'; 65536]).unwrap();
    let output = support::output_within(
        Command::new(executable).current_dir(dir.path()),
        &[],
        Duration::from_secs(15),
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"3\n3\n");
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn blocking_completion_reaches_a_ready_peer_behind_eight_parked_owners() {
    let source = include_str!("fixtures/actor/blocking_parked/main.plenty");
    let (dir, executable) = support::build_file(source);
    support::assert_success(
        Command::new("mkfifo")
            .arg(dir.path().join("blocking-gate.fifo"))
            .output()
            .unwrap(),
    );
    let output = support::output_within(
        Command::new(executable).current_dir(dir.path()),
        &[],
        Duration::from_secs(30),
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"1\n9\n1\n9\n");
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn blocking_completion_reaches_a_continuously_busy_pinned_home() {
    use rustix::fs::{CWD, Mode, OFlags, mkfifoat, open};
    use rustix::io::Errno;
    use std::net::TcpListener;
    use std::time::Instant;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let source = include_str!("fixtures/actor/blocking_busy/main.plenty")
        .replace("PORT", &listener.local_addr().unwrap().port().to_string());
    let (dir, executable) = support::build_file(&source);
    let fifo = dir.path().join("blocking-gate.fifo");
    mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR).unwrap();
    listener.set_nonblocking(true).unwrap();
    let limit = Duration::from_secs(15);
    let output = std::thread::scope(|scope| {
        let run = scope.spawn(|| {
            support::output_within(Command::new(executable).current_dir(dir.path()), &[], limit)
        });
        let until = Instant::now() + limit;
        let accept = || loop {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_read_timeout(Some(limit)).unwrap();
                    break socket;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < until, "actor did not connect");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => panic!("actor connection failed: {error}"),
            }
        };
        let mut owner = accept();
        let mut peers = [accept(), accept()];
        let mut signal = [0];
        for peer in &mut peers {
            peer.read_exact(&mut signal).unwrap();
            assert_eq!(signal, *b"r");
        }
        let mut writer = loop {
            match open(&fifo, OFlags::WRONLY | OFlags::NONBLOCK, Mode::empty()) {
                Ok(fd) => break std::fs::File::from(fd),
                Err(Errno::NXIO) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => panic!("blocking worker did not open FIFO: {error}"),
            }
        };
        writer.write_all(b"go").unwrap();
        drop(writer);
        owner.read_exact(&mut signal).unwrap();
        assert_eq!(signal, *b"d");
        for peer in &mut peers {
            peer.write_all(b"s").unwrap();
        }
        run.join().unwrap()
    });
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"3\n");
}

#[test]
fn blocking_pool_and_job_identities_are_opaque() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        ("offload.Pool(1u64)", "Pool.__new__` is private"),
        ("offload.PoolKey(1u64, 2u64)", "PoolKey.__new__` is private"),
        (
            "offload.JobId(offload.PoolKey(1u64, 2u64), 1u64)",
            "JobId.__new__` is private",
        ),
        (
            "offload.Job[AllocError](offload.JobId(offload.PoolKey(1u64, 2u64), 1u64), 1u64, 1u64, 1u64, True)",
            "Job.__new__` is private",
        ),
        (
            "offload.raw_attach(1u64)",
            "private or is not a declared export",
        ),
        (
            "offload.actor_clear(0u64)",
            "private or is not a declared export",
        ),
    ];
    for (expression, message) in cases {
        let source = format!(
            "import std.actor.blocking as offload\n\ndef main() -> ():\n    _ = {expression}\n"
        );
        let path = support::write_main(dir.path(), &source);
        let error = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
    }
    std::fs::write(
        dir.path().join("forged.plentyi"),
        "pub extern def read(frame: u64) -> i64 = \"plenty_blocking_input_len\"\n",
    )
    .unwrap();
    let path = support::write_main(
        dir.path(),
        "import forged\n\ndef main() -> ():\n    _ = forged.read(0u64)\n",
    );
    let error = plenty::check_file(&path, None).unwrap_err().to_string();
    assert!(
        error.contains("reserved main/plenty_ namespaces"),
        "{error}"
    );
}

#[test]
fn blocking_pool_admin_stays_on_controller_and_job_is_affine() {
    let source = include_str!("fixtures/actor/blocking_pool/main.plenty");
    let in_callback = source.replacen(
        "        self.submit(ctx)",
        "        drop(open_pool(&Limits(1, 1, 1, 1, 1)))\n        self.submit(ctx)",
        1,
    );
    let error = support::check_file_error(&in_callback);
    assert!(
        error.contains("actor callback may block its stage"),
        "{error}"
    );
    assert!(error.contains("plenty_blocking_open"), "{error}");

    let copy_job = source.replace("self.job = Some(job)", "drop(copy(&job).unwrap())");
    let error = support::check_file_error(&copy_job);
    assert!(error.contains("this resource cannot be copied"), "{error}");
}

/// One acceptor and one actor per connection; see the example's header.
const ECHO_SERVER: &str = include_str!("../examples/actor_echo.plenty");

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn worker_heaps_contain_a_trap_while_two_guarded_stacks_are_parked() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/actor/worker_heap");
    let object = dir.path().join("probe.o");
    support::assert_success(
        Command::new("cc")
            .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-c"])
            .arg(fixture.join("probe.c"))
            .arg("-o")
            .arg(&object)
            .output()
            .unwrap(),
    );
    for optimize in [false, true] {
        let executable = dir.path().join("probe");
        plenty::compile_file_to_executable_with_options(
            &fixture.join("main.plenty"),
            &executable,
            None,
            &plenty::CompileOptions {
                optimize,
                executable_exports: Some("probe".into()),
                link_args: vec![object.as_os_str().into(), "-Wl,--wrap=close".into()],
                ..Default::default()
            },
        )
        .unwrap();
        let output =
            support::output_within(&mut Command::new(executable), &[], Duration::from_secs(10));
        assert!(output.status.success(), "optimize={optimize}: {output:?}");
        assert_eq!(
            output.stdout,
            b"serial 0 remaining 0 0 0 0\nserial 0 remaining 0 0 0 0\n"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("unwrap on Err"), "{stderr}");
        assert_eq!(stderr.matches("contained in an actor").count(), 2);
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn budgeted_handlers_interleave_contain_traps_and_release_suspended_state() {
    for (source, expected) in [
        (
            include_str!("fixtures/actor/stage_budget.plenty"),
            "extra charges 24\nfirst turns 0 1 1\nresumed 1 0\n",
        ),
        (
            include_str!("fixtures/actor/inherited_budget.plenty"),
            "child 4916195637933133664\nparent\nchild 4916195637933133664\nparent\nrestarts 1\n",
        ),
        (
            include_str!("fixtures/actor/budget.plenty"),
            "begin 1\nbegin 2\nend 2 4 1\nend 1 13332162496501747840 0\nlive 0\n",
        ),
        (
            include_str!("fixtures/actor/budget_shutdown.plenty"),
            "parked True True True\npeer 2\ndrop 2\ntimed out\ncancelled\ndrop 3\nreleased 0 0 0\nreused True\ndrop 4\n",
        ),
        (
            include_str!("fixtures/actor/budget_rebuild.plenty"),
            "gone 0\ngone 1\ngone 2\ngone 3\nlive 0\n",
        ),
        (
            include_str!("fixtures/actor/budget_supervision.plenty"),
            "construct 1\nparent begins\nlocked result 10000\nchild begins\nchild traps 6000\nparent resumes 100042 0\nconstruct 2\nchild stopped\ncounts 1 1 0\n",
        ),
    ] {
        check_actor_fixture(source, expected);
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn socket_waits_resume_through_helpers_and_release_suspended_state() {
    for (source, expected) in [
        (
            include_str!("fixtures/actor/socket_wait.plenty"),
            "parked True\ncancelled run True\nreply 97\nreply 1\nreply 2\nreply 3\nlive 0\n",
        ),
        (
            include_str!("fixtures/actor/borrowed_watch.plenty"),
            "ready 0 1\nready 0 0\n",
        ),
        (
            include_str!("fixtures/actor/parked_watch.plenty"),
            "parked True 1 True\npeer True\nordered True\nparked True 0 True\nordered True\nsame batch True\n",
        ),
        (
            include_str!("fixtures/actor/socket_backpressure.plenty"),
            "writer suspended True\nstopped 2 failures 0 0 heaps 0\n",
        ),
        (
            include_str!("fixtures/actor/socket_datagram.plenty"),
            "datagram wait True\nreply 1 88 heaps 0\n",
        ),
        (
            include_str!("fixtures/actor/socket_wait_shutdown.plenty"),
            "extra descriptors 0 live 0\n",
        ),
    ] {
        check_actor_fixture(source, expected);
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
fn check_actor_fixture(source: &str, expected: &str) {
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let input = support::write_main(dir.path(), source);
        let executable = dir.path().join("actor");
        plenty::compile_file_to_executable_with_options(
            &input,
            &executable,
            None,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap();
        let output =
            support::output_within(&mut Command::new(executable), &[], Duration::from_secs(10));
        assert!(
            output.status.success(),
            "optimize={optimize}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "optimize={optimize}"
        );
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_reserves_large_callback_frames_before_admission() {
    let (dir, executable) = support::build_file(include_str!("fixtures/actor/budget_admit.plenty"));
    let shim = dir.path().join("admission.c");
    let library = dir.path().join("admission.so");
    // Refuse the first large activation reservation only. The 64 GiB heap
    // arena, ordinary stacks, and subsequent retries remain available.
    std::fs::write(
        &shim,
        r#"
#define _GNU_SOURCE
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <errno.h>
void *mmap(void *p, size_t n, int prot, int flags, int fd, off_t off) {
    static int refused = 0;
    size_t normal_stack = 1048576 + 3 * sysconf(_SC_PAGESIZE);
    if (!refused && prot == PROT_NONE && n > normal_stack && n < 2097152) {
        refused = 1;
        errno = ENOMEM;
        return MAP_FAILED;
    }
    return (void *)syscall(SYS_mmap, p, n, prot, flags, fd, off);
}
"#,
    )
    .unwrap();
    let built = Command::new("cc")
        .args(["-shared", "-fPIC"])
        .arg(&shim)
        .arg("-o")
        .arg(&library)
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let output = Command::new(executable)
        .env("LD_PRELOAD", library)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "refused 0 0 0 0\nchild frame reserved True\nfresh True True\nclosed 0 0\n"
    );
}

#[test]
fn actor_observations_preserve_complete_lines_across_yields_and_traps() {
    let source = include_str!("fixtures/actor/observation_lines.plenty");
    let (_dir, executable) = support::build_file(source);
    let output = support::output_within(&mut Command::new(executable), &[], Duration::from_secs(8));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("actor observation log overflow"),
        "{stderr}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines: Vec<_> = stdout.lines().collect();
    assert_eq!(lines.pop(), Some("4 1"));
    for tag in 0..4 {
        let prefix = format!("writer {tag} ");
        let records = lines
            .iter()
            .filter(|s| s.starts_with(&prefix))
            .copied()
            .collect::<Vec<_>>();
        let expected = (0..24)
            .map(|n| format!("{prefix}finished record {n}"))
            .collect::<Vec<_>>();
        assert_eq!(records, expected);
    }
    assert_eq!(lines.len(), 96);
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn kill_ends_an_actor_in_any_state_and_tells_its_parent_once() {
    check_actor_fixture(
        include_str!("fixtures/actor/kill.plenty"),
        "serial killed 21 wrong 0 stopped 22 other 0 0 live 0\n\
         extra descriptors 0 heaps 0\n\
         parallel killed 21 wrong 0 stopped 22 other 0 0 live 0\n\
         parallel killed 21 wrong 0 stopped 22 other 0 0 live 0\n\
         extra descriptors 0 heaps 0\n",
    );
    check_actor_fixture(
        include_str!("fixtures/actor/kill_destructor.plenty"),
        "1 True 0 0\ndrop 1\n2 True 0 0\ndrop 2\n3 True 0 0\n4 True 0 0\ndrop 4\n",
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn kill_overrides_restarts_requests_and_unfinished_spawns() {
    check_actor_fixture(
        include_str!("fixtures/actor/kill_edges.plenty"),
        "Role.Supervised killed 1 stopped 0 other 0 gone 0 hooks 1 after 0 stats 2 2 0 0 0 0\n\
             Role.Supervised killed 1 stopped 0 other 0 gone 0 hooks 1 after 0 stats 2 2 0 0 0 0\n\
             Role.Requesting killed 1 stopped 0 other 0 gone 1 hooks 1 after 0 stats 2 2 0 0 0 0\n\
             Role.Requesting killed 1 stopped 0 other 0 gone 1 hooks 1 after 0 stats 2 2 0 0 0 0\n\
             Role.SelfKiller killed 0 stopped 1 other 0 gone 0 hooks 1 after 1 stats 2 2 0 0 0 0\n\
             Role.SelfKiller killed 0 stopped 1 other 0 gone 0 hooks 1 after 1 stats 2 2 0 0 0 0\n\
             Role.Orphaning killed 1 stopped 0 other 0 gone 0 hooks 2 after 1 stats 3 3 0 0 0 1\n\
             Role.Orphaning killed 1 stopped 0 other 0 gone 0 hooks 2 after 1 stats 3 3 0 0 0 1\n\
             Role.Eager killed 1 stopped 0 other 0 gone 0 hooks 0 after 0 stats 2 2 0 0 0 0\n\
             Role.Eager killed 1 stopped 0 other 0 gone 0 hooks 0 after 0 stats 2 2 0 0 0 0\n\
             Role.Rebuilding killed 1 stopped 0 other 0 gone 0 hooks 1 after 1 stats 3 3 1 0 0 0\n\
             Role.Rebuilding killed 1 stopped 0 other 0 gone 0 hooks 1 after 1 stats 3 3 1 0 0 0\n\
             controller True False 0\n\
         suspended True 1 True False 0\n\
         controller True False True False\n\
         live 0 heaps 0\n",
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn kill_races_with_stops_traps_and_other_kills() {
    let stage = "downs 3200 wrong 0\n\
                 some killed True none unasked True\n\
                 ended True failed 0 live 0 heaps 0\n";
    check_actor_fixture(
        include_str!("fixtures/actor/kill_race.plenty"),
        &stage.repeat(2),
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn a_kill_wakes_a_worker_that_is_about_to_sleep() {
    check_actor_fixture(
        include_str!("fixtures/actor/kill_wake.plenty"),
        "ended True killed 2000\n",
    );
}

/// Three children of one supervisor: one exhausts its heap, one replies with
/// text built in its own heap and stops, one traps. Then mailbox overflow and
/// sends to a stopped actor.
const SUPERVISOR: &str = include_str!("fixtures/actor/supervise.plenty");

/// Timers, request-reply and restart under one lead actor.
const TIMERS: &str = include_str!("fixtures/actor/timers.plenty");

/// Admission under injected allocation failure.
const ADMISSION: &str = include_str!("fixtures/actor/admit.plenty");

/// One actor watching two sockets; see the fixture's header.
const WATCH: &str = include_str!("fixtures/actor/watch.plenty");

/// Compiles with `--test-hooks`, which the library API does not expose.
fn build_with_hooks(source: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    support::write_main(dir.path(), source);
    let output = Command::new(env!("CARGO_BIN_EXE_plenty"))
        .args(["--compile", "main.plenty", "--test-hooks", "-o", "program"])
        .current_dir(dir.path())
        .env("TMPDIR", dir.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let executable = dir.path().join("program");
    (dir, executable)
}

/// Deterministic bytes that never start with `X`.
fn payload(seed: u64, length: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    let mut bytes = Vec::with_capacity(length);
    for _ in 0..length {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        bytes.push((state >> 33) as u8);
    }
    bytes[0] = b'a';
    bytes
}

/// Sends `data` while reading the echo, then returns everything read.
fn echo(port: u16, data: Vec<u8>) -> Vec<u8> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let sender = std::thread::spawn(move || {
        for chunk in data.chunks(7919) {
            writer.write_all(chunk).unwrap();
        }
        writer.shutdown(Shutdown::Write).unwrap();
    });
    let mut received = Vec::new();
    stream.read_to_end(&mut received).unwrap();
    sender.join().unwrap();
    received
}

#[test]
fn echo_server_serves_many_connections_and_contains_a_trap() {
    const GOOD: usize = 40;
    let source = ECHO_SERVER.replace(
        "const connections: i64 = 3\n",
        &format!("const connections: i64 = {}\n", GOOD + 1),
    );
    assert_ne!(source, ECHO_SERVER);
    let (_dir, executable) = support::build_file(&source);
    let mut child = Command::new(executable)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap());
    let mut port = String::new();
    lines.read_line(&mut port).unwrap();
    let port: u16 = port.trim().parse().unwrap();

    // The faulty connection traps while the others are open; discarding its
    // heap closes its socket.
    let mut bad = TcpStream::connect(("127.0.0.1", port)).unwrap();
    bad.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    bad.write_all(b"Xboom").unwrap();
    let clients: Vec<_> = (0..GOOD)
        .map(|index| {
            std::thread::spawn(move || {
                let data = payload(index as u64, 50_000 + index * 997);
                let received = echo(port, data.clone());
                assert!(
                    received == data,
                    "connection {index} was not echoed exactly"
                );
            })
        })
        .collect();
    let mut rest = Vec::new();
    match bad.read_to_end(&mut rest) {
        Ok(count) => assert_eq!(count, 0),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset),
    }
    for client in clients {
        client.join().unwrap();
    }
    let mut summary = String::new();
    lines.read_to_string(&mut summary).unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    let status = child.wait().unwrap();
    assert!(status.success(), "{status:?}: {stderr}");
    assert!(stderr.contains("unwrap on Nothing"), "{stderr}");
    // The acceptor and every connection started; every heap is gone.
    let prefix = format!(
        "std.actor.Stats(started={}, stopped={}, failed=0, trapped=1, restarted=0,",
        GOOD + 2,
        GOOD + 1
    );
    assert!(summary.starts_with(&prefix), "{summary}");
    assert!(summary.trim_end().ends_with("lost=0) 0 0 0"), "{summary}");
}

#[test]
fn supervisor_receives_errors_traps_and_stops() {
    let (_dir, executable) = support::build_file(SUPERVISOR);
    let output = Command::new(executable).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("unwrap on Nothing"), "{stderr}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "down 1 11 std.actor.Exit[AllocError].Failed(AllocError.OutOfMemory)\n\
         0 got reply from 12\n\
         down 2 12 std.actor.Exit[AllocError].Stopped\n\
         down 3 13 std.actor.Exit[AllocError].Trapped(std.actor.TrapKind.Unwrap)\n\
         std.actor.Stats(started=4, stopped=2, failed=1, trapped=1, restarted=0, delivered=7, full=0, gone=0, lost=0) 0 0 0\n\
         gone Note.Text(\"late\")\n\
         sent\n\
         full Note.Text(\"second\")\n\
         9 got first\n\
         gone Note.Text(\"third\")\n\
         std.actor.Stats(started=1, stopped=1, failed=0, trapped=0, restarted=0, delivered=1, full=1, gone=1, lost=0) 0 0\n"
    );
}

/// Timer, reply and exit order depends on timing, so lines are compared
/// sorted; each counter's own lines stay in order.
#[test]
fn timers_requests_and_restarts() {
    let (_dir, executable) = support::build_file(TIMERS);
    let output = Command::new(executable).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(stderr.matches("unwrap on Nothing").count(), 3, "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines: Vec<&str> = stdout.lines().collect();
    for ordered in [["tick 1", "tick 2", "tick 3"], ["up 1", "up 2", "up 3"]] {
        let positions: Vec<usize> = ordered
            .iter()
            .map(|line| lines.iter().position(|l| l == line).unwrap())
            .collect();
        assert!(positions.is_sorted(), "{stdout}");
    }
    lines.sort_unstable();
    let exit = "std.actor.Exit[AllocError | IoError | OverflowError[i64]]";
    let mut expected = vec![
        "cancelled True False".to_string(),
        "restart True False".into(),
        "again True".into(),
        "asked answer 49".into(),
        "waited timed out".into(),
        "abandoned gone".into(),
        "late reply refused True".into(),
        "timer 1".into(),
        "tick 1".into(),
        "tick 2".into(),
        "tick 3".into(),
        "up 1".into(),
        "up 2".into(),
        "up 3".into(),
        format!("down server {exit}.Stopped"),
        format!("down slow {exit}.Stopped"),
        format!("down quitter {exit}.Stopped"),
        format!("down phoenix {exit}.Trapped(std.actor.TrapKind.Unwrap)"),
        "std.actor.Stats(started=5, stopped=4, failed=0, trapped=3, restarted=2, delivered=21, full=0, gone=2, lost=0) 0".into(),
        "no timer".into(),
        "zero period".into(),
    ];
    expected.sort_unstable();
    assert_eq!(lines, expected, "{stdout}");
}

/// `Context.resize_mailbox`: a fresh child, a drained one, a restarted one,
/// one with mail, a stopped one, actors that are no children, a size that
/// cannot be allocated, and a new child in the slot of a resized one.
#[test]
fn a_parent_resizes_the_empty_mailbox_of_a_live_child() {
    let source = include_str!("fixtures/actor/resize_mailbox.plenty");
    for parallel in ["False", "True"] {
        let source = source.replace(
            "parallel: bool = False",
            &format!("parallel: bool = {parallel}"),
        );
        let (_dir, executable) = support::build_file(&source);
        let output = Command::new(executable).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert_eq!(stderr.matches("unwrap on Nothing").count(), 1, "{stderr}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "15 90\n",
            "parallel {parallel}: {stderr}"
        );
    }
}

/// The two sockets' readiness arrives in epoll order, so those lines are
/// compared sorted.
#[test]
fn ready_mail_names_its_handle_and_is_queued_once() {
    let (_dir, executable) = support::build_file(WATCH);
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut lines: Vec<&str> = stdout.lines().collect();
    lines[1..3].sort_unstable();
    assert_eq!(
        lines,
        [
            "same True False",
            "ready first 1 then WouldBlock",
            "ready second 1 then WouldBlock",
            "done",
            "3 0 0"
        ],
        "{stdout}"
    );
}

#[test]
fn admission_reports_allocation_failure() {
    let (_dir, executable) = build_with_hooks(ADMISSION);
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "refused 0 0\nstarted 2\nthen admitted 0 0\n"
    );
}

#[test]
fn stage_checkpoint_budget_requires_a_positive_count() {
    let source = include_str!("fixtures/actor/stage_budget.plenty");
    for invalid in ["0", "-1"] {
        let error = support::check_file_error(&source.replace(
            "checkpoint_budget=1)",
            &format!("checkpoint_budget={invalid})"),
        ));
        assert!(error.contains("Positive[i64]"), "{error}");
    }
}

/// A heap limit has a type for its lower bound; `max_heap_limit` is a fixed
/// ceiling, so a larger limit is a programming error and traps.
#[test]
fn heap_limits_reject_zero_and_trap_above_the_ceiling() {
    let start = "    refused = actors.start(Node(1), 65536)\n";
    let error = support::check_file_error(
        &ADMISSION.replace(start, "    refused = actors.start(Node(1), 0)\n"),
    );
    assert!(
        error.contains("literal is not a `Positive[i64]`"),
        "{error}"
    );
    let error = support::check_file_error(
        &ADMISSION.replace(start, "    refused = actors.start(Node(1), 67108865)\n"),
    );
    assert!(
        error.contains("constant argument `limit` is 67108865"),
        "{error}"
    );
    let (_dir, executable) = build_with_hooks(&ADMISSION.replace(
        start,
        "    refused = actors.start(Node(1), Positive.try_from(67108865).unwrap())\n",
    ));
    let output = Command::new(executable).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains(": std.actor.Stage.start: limit is above max_heap_limit\n"),
        "{stderr}"
    );
}

#[test]
fn raw_actor_builtins_are_reserved_for_std() {
    for call in [
        "__actor_heap(0, 0)",
        "__actor_forget(5)",
        "__actor_run(0, main)",
        "__actor_turn(0, main)",
        "__actor_bound(0, main)",
        "__actor_operation(0)",
        "__actor_parallel_check(main)",
        "__actor_admit(1, 1, 1)",
        "__actor_handoff(1, 1, 1, 1)",
        "__actor_frame_bytes(main)",
        "__actor_resident(0, main)",
        "__actor_resident_bytes(main)",
        "__actor_own_text(1)",
        "__actor_lend(1)",
    ] {
        let name = call.split('(').next().unwrap();
        let error = support::check_file_error(&format!("def main() -> ():\n    x = {call}\n"));
        assert!(
            error.contains(&format!("`{name}` is reserved for the standard library")),
            "{error}"
        );
    }
}

/// A node for the spawn-hook checks: `FIELD`, `RECEIVER` and `BODY` vary.
const HOOK_NODE: &str = r#"
from std.actor import Address, Context, Mail, stage
from std.sync import Mutex

pub class Node:
    pub value: FIELD

    pub def started(self: &mut Node, context: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, AllocError], context: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        Ok(())

    pub def spawn(RECEIVER, tag: i64, child: Address, context: &mut Context[i64, AllocError]) -> Result[Option[Node], AllocError]:
        BODY

def main() -> Result[(), AllocError]:
    mut actors = stage[Node, i64, AllocError](4, 4, 4).unwrap()
    actors.start(Node(INIT), 65536).unwrap()
    Ok(())
"#;

fn hook_node(field: &str, receiver: &str, body: &str, init: &str) -> String {
    HOOK_NODE
        .replace("FIELD", field)
        .replace("RECEIVER", receiver)
        .replace("BODY", body)
        .replace("INIT", init)
}

/// The spawn hook runs with the child's heap current, so it borrows the
/// parent's node shared, and the node cannot hold values that a shared borrow
/// aliases or changes across heaps.
#[test]
fn spawn_hook_cannot_move_values_between_heaps() {
    // Allocated in the child's heap and kept by the parent, then moved out.
    let error = support::check_file_error(&hook_node(
        "list[list[i64]]",
        "self: &mut Node",
        "self.value.append([tag]?)?\n        Ok(Some(Node(replace(self.value, []?))))",
        "[]?",
    ));
    assert!(
        error.contains("run_spawn") && error.contains("cannot borrow shared reference as mutable"),
        "{error}"
    );
    // `Mutex.lock` gives `&mut` through a shared borrow.
    let error = support::check_file_error(&hook_node(
        "Mutex[list[i64]]",
        "self",
        "Ok(Nothing)",
        "Mutex[list[i64]]([]?)",
    ));
    assert!(
        error.contains(
            "an actor node cannot hold `std.sync.Mutex[list[i64]]` (field `value` of `Node`)"
        ),
        "{error}"
    );
    // `Stage.node` would let a caller copy text that ends with the heap.
    let error = support::check_file_error(
        &hook_node("Option[str]", "self", "Ok(Nothing)", "Nothing").replace(
            "    actors.start(Node(Nothing), 65536).unwrap()\n",
            "    root = actors.start(Node(Nothing), 65536).unwrap()\n    drop(actors.node(root))\n",
        ),
    );
    assert!(
        error.contains("`Stage.node` cannot lend `Node`, which holds `str`"),
        "{error}"
    );
    // `Bytes` is allowed.
    let source = hook_node(
        "std.bytes.Bytes",
        "self",
        "Ok(Some(Node(std.bytes.with_capacity(self.value.len()).unwrap())))",
        "std.bytes.with_capacity(4).unwrap()",
    )
    .replace("from std.sync import Mutex", "import std.bytes");
    let dir = tempfile::tempdir().unwrap();
    let path = support::write_main(dir.path(), &source);
    plenty::check_file(&path, None).unwrap_or_else(|error| panic!("{error}"));
}

const OBSERVED_NODE: &str = r#"
from std.actor import Address, Context, Mail, stage
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, milliseconds, seconds

type Fault = AllocError | OverflowError[i64]

pub class Node:
    pub count: i64
    pub values: list[i64]

    pub def started(self: &mut Node, context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        self.count += 1
        self.values = [self.count]?
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, Fault], context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match mail:
            case Mail.Message(value):
                if value < 0:
                    absent: Option[i64] = Nothing
                    drop(absent.unwrap())
                self.count += value
            case _:
                pass
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, Fault]) -> Result[Option[Node], Fault]:
        Ok(Nothing)

def main() -> ():
    mut actors = stage[Node, i64, Fault](1, 4, 1).unwrap()
    first = actors.start(Node(40, list[i64].new().unwrap()), 65536).unwrap()
    BODY
"#;

/// A capacity that cannot be allocated is `CapacityOverflow`, negative
/// included (B92 invalid-argument policy).
#[test]
fn impossible_stage_capacities_are_capacity_overflow() {
    let source = OBSERVED_NODE
        .replace(
            "    BODY",
            r#"    print(str.repr(stage[Node, i64, Fault](-1, 4, 1))?)?
    print(str.repr(stage[Node, i64, Fault](1048577, 4, 1))?)?"#,
        )
        .replace(
            "def main() -> ():",
            "def main() -> Result[(), AllocError | IoError]:",
        );
    let source = format!("{source}    Ok(())\n");
    let output = support::run_file_stdout(&source);
    let line = "Result[std.actor.Stage[Node, i64, AllocError | OverflowError[i64]], std.actor.StageError].Err(std.actor.StageError.Allocation(AllocError.CapacityOverflow))";
    assert_eq!(output, format!("{line}\n{line}"), "{source}");
}

#[test]
fn node_observation_tracks_lifetime_and_copies_outside_the_heap() {
    let source = OBSERVED_NODE
        .replace(
            "from std.sync import CancellationToken",
            "from std.sync import CancellationToken\nfrom std.ready import WaitError",
        )
        .replace(
            "from std.time import deadline_after",
            "from std.time import deadline_at, deadline_after",
        )
        .replace(
            "    BODY",
            r#"    print(actors.node(first).unwrap().count).unwrap()
    snapshot = copy(actors.node(first).unwrap().values).unwrap()
    token = CancellationToken().unwrap()
    actors.send(first, 1).unwrap()
    # An expired scheduling turn must leave the message queued. This forces
    # the path that used to occur only when the suite descheduled this test.
    expired = actors.run(&deadline_at(&monotonic_now()), &token)
    print(expired.is_err(), actors.node(first).unwrap().count).unwrap()
    # Stage.run keeps waiting while a node is alive, even after its mailbox
    # drains. Observe completion between bounded turns instead of assuming
    # that the first one-millisecond turn dispatches the message.
    limit = deadline_after(&monotonic_now(), &seconds(5)).unwrap()
    while actors.node(first).unwrap().count == 41 and not limit.expired(&monotonic_now()):
        match actors.run(&deadline_after(&monotonic_now(), &milliseconds(1)).unwrap(), &token):
            case Err(WaitError.TimedOut):
                pass
            case _ as other:
                other.expect("actor stage failed before observation completed")
    print(actors.node(first).unwrap().count).unwrap()
    drop(actors.stop_actor(first))
    actors.run(&deadline_after(&monotonic_now(), &seconds(5)).unwrap(), &token).unwrap()
    print(actors.node(first).is_none()).unwrap()
    second = actors.start(Node(7, list[i64].new().unwrap()), 65536).unwrap()
    print(actors.node(first).is_none(), actors.node(second).unwrap().count).unwrap()
    actors.send(second, -1).unwrap()
    actors.run(&deadline_after(&monotonic_now(), &seconds(5)).unwrap(), &token).unwrap()
    print(actors.node(second).is_none(), actors.stats().trapped).unwrap()
    drop(actors)
    print(snapshot).unwrap()"#,
        );
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let input = support::write_main(dir.path(), &source);
        let executable = dir.path().join("program");
        plenty::compile_file_to_executable_with_options(
            &input,
            &executable,
            None,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("optimize={optimize}: {error}\n{source}"));
        let output =
            support::output_within(&mut Command::new(executable), &[], Duration::from_secs(15));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "optimize={optimize}: {stderr}");
        assert!(stderr.contains("unwrap on Nothing"), "{stderr}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "41\nTrue 41\n42\nTrue\nTrue 8\nTrue 1\n[41]\n",
            "optimize={optimize}"
        );
    }
}

#[test]
fn borrowed_node_prevents_stage_mutation_or_destruction() {
    for action in [
        "drop(actors.stop_actor(first))",
        "drop(actors.send(first, 1))",
        "actors.shutdown()",
        "drop(actors.start(Node(0, list[i64].new().unwrap()), 65536))",
        "drop(actors.run(&deadline_after(&monotonic_now(), &seconds(1)).unwrap(), &CancellationToken().unwrap()))",
        "drop(actors)",
    ] {
        let body = format!(
            "observed = actors.node(first).unwrap()\n    {action}\n    print(observed.count).unwrap()"
        );
        let error = support::check_file_error(&OBSERVED_NODE.replace("BODY", &body));
        assert!(error.contains("borrow"), "{action}: {error}");
    }
}

#[test]
fn runnable_stage_respects_its_deadline() {
    let source = OBSERVED_NODE
        .replace("self.count += value", "self.count += value\n                context.send(context.address(), 1).unwrap()")
        .replace("    BODY", r#"    actors.send(first, 1).unwrap()
    # A turn may expire before dispatch. Require observed progress within
    # the overall bound while retaining the per-turn deadline assertion.
    limit = deadline_after(&monotonic_now(), &seconds(5)).unwrap()
    while actors.node(first).unwrap().count == 41 and not limit.expired(&monotonic_now()):
        result = actors.run(&deadline_after(&monotonic_now(), &milliseconds(20)).unwrap(), &CancellationToken().unwrap())
        match result:
            case Err(error):
                print(error).unwrap()
            case Ok(_):
                print("completed").unwrap()
    print(actors.node(first).unwrap().count > 41).unwrap()"#);
    let (_dir, executable) = support::build_file(&source);
    let output = support::output_within(&mut Command::new(executable), &[], Duration::from_secs(5));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("TimedOut"), "{stdout}");
    assert!(stdout.ends_with("True\n"), "{stdout}");
}

const ISOLATED_SPAWN: &str = r#"
import observations
import std.fs
import std.path
from std.actor import Address, Context, Mail, heaps_live, heap_bytes_used, heap_bytes_committed, stage
from std.net import listen, loopback_v4
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

@copy
pub enum Fault:
    Detail(str)

def descriptors() -> Result[i64, IoError | OverflowError[i64]]:
    mut count = 0
    for entry in std.fs.entries(std.fs.read_dir(&std.path.from_text("/proc/self/fd")?)?):
        entry?
        count += 1
    Ok(count)

pub class Node:
    pub parent: bool
    pub attempt: i64
    pub child: Option[Address]

    pub def started(self: &mut Node, context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        if self.parent:
            # A full mailbox cannot prevent constructor failure notices.
            context.send(context.address(), 0).unwrap()
            child = context.SPAWN(0, 65536).unwrap()
            self.child = Some(child)
            if RESTART:
                drop(context.restart(child, 3, &seconds(60)))
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, Fault], context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match mail:
            case Mail.Message(_):
                if RESTART:
                    if self.parent:
                        self.attempt = 1
                        context.send(self.child.unwrap(), 0).unwrap()
                    else:
                        absent: Option[i64] = Nothing
                        drop(absent.unwrap())
            case Mail.Down(_, tag, exit):
                observations.record(f"{tag} {exit}".unwrap())
                timer = context.after(&seconds(60), 88).unwrap()
                drop(context.cancel(timer))
                # This constructor fixture makes at most four attempts.
                unchecked:
                    self.attempt += 1
                if RESTART or self.attempt == 4:
                    context.stop()
                else:
                    drop(context.SPAWN(self.attempt, 65536).unwrap())
            case _:
                pass
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, Fault]) -> Result[Option[Node], Fault]:
        # A failed hook must reclaim its timers and tracked descriptors too.
        drop(context.after(&seconds(60), 99).unwrap())
        socket = listen(&loopback_v4(0u16), 1).unwrap()
        if RESTART:
            if self.attempt > 0:
                return Err(Fault.Detail(str.from(42).unwrap()))
            return Ok(Some(Node(False, 0, Nothing)))
        if tag == 0:
            return Err(Fault.Detail(str.from(42).unwrap()))
        if tag == 1:
            absent: Option[i64] = Nothing
            drop(absent.unwrap())
        if tag == 2:
            return Ok(Nothing)
        # No work; test successful construction and normal child retirement.
        Ok(Some(Node(False, 0, Nothing)))

def main() -> ():
    before = descriptors().unwrap()
    mut actors = stage[Node, i64, Fault](2, 1, 2).unwrap()
    actors.add_timers(1).unwrap()
    root = actors.start(Node(True, 0, Nothing), 65536).unwrap()
    RUN
    observations.flush()
    print(actors.stats().started, actors.stats().stopped, actors.stats().failed, actors.stats().trapped).unwrap()
    drop(actors)
    print(heaps_live(), heap_bytes_used(), heap_bytes_committed()).unwrap()
    print(descriptors().unwrap() == before).unwrap()
"#;

#[test]
fn isolated_construction_failures_notify_parent_and_recover_capacity() {
    let source = ISOLATED_SPAWN
        .replace("SPAWN", "spawn_isolated")
        .replace("RESTART", "False")
        .replace("        Ok(())\n\n    pub def receive", "        else:\n            context.stop()\n        Ok(())\n\n    pub def receive")
        .replace("RUN", "actors.run(&deadline_after(&monotonic_now(), &seconds(5)).unwrap(), &CancellationToken().unwrap()).unwrap()");
    let (_dir, executable) = support::build_file(&source);
    let output =
        support::output_within(&mut Command::new(executable), &[], Duration::from_secs(10));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("0 std.actor.Exit[Fault].Failed(Fault.Detail(\"42\"))"),
        "{stdout}"
    );
    assert!(
        stdout.contains("1 std.actor.Exit[Fault].Trapped(std.actor.TrapKind.Unwrap)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("2 std.actor.Exit[Fault].Stopped"),
        "{stdout}"
    );
    assert!(
        stdout.contains("3 std.actor.Exit[Fault].Stopped"),
        "{stdout}"
    );
    assert!(stdout.ends_with("5 3 1 1\n0 0 0\nTrue\n"), "{stdout}");
}

#[test]
fn isolated_restart_constructor_failure_cleans_new_timers_and_notifies_parent() {
    for (failure, exit, counts) in [
        (
            "return Err(Fault.Detail(str.from(42).unwrap()))",
            "Failed(Fault.Detail(\"42\"))",
            "2 1 1 1",
        ),
        ("return Ok(Nothing)", "Stopped", "2 2 0 1"),
        (
            "absent: Option[i64] = Nothing\n                drop(absent.unwrap())",
            "Trapped(std.actor.TrapKind.Unwrap)",
            "2 1 0 2",
        ),
    ] {
        let source = ISOLATED_SPAWN
            .replace("SPAWN", "spawn_isolated")
            .replace("RESTART", "True")
            .replace("if self.attempt > 0:\n                return Err(Fault.Detail(str.from(42).unwrap()))", &format!("if self.attempt > 0:\n                {failure}"))
            .replace("RUN", "actors.run(&deadline_after(&monotonic_now(), &seconds(5)).unwrap(), &CancellationToken().unwrap()).unwrap()");
        let (_dir, executable) = support::build_file(&source);
        let output =
            support::output_within(&mut Command::new(executable), &[], Duration::from_secs(10));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains(&format!("0 std.actor.Exit[Fault].{exit}")),
            "{stdout}"
        );
        assert!(
            stdout.ends_with(&format!("{counts}\n0 0 0\nTrue\n")),
            "{stdout}"
        );
    }
}

#[test]
fn ordinary_constructor_failure_still_ends_parent() {
    let source = ISOLATED_SPAWN
        .replace("SPAWN", "spawn")
        .replace("RESTART", "False")
        .replace("RUN", "print(actors.node(root).is_none()).unwrap()");
    let (_dir, executable) = support::build_file(&source);
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "True\n1 0 1 0\n0 0 0\nTrue\n"
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
/// The parallel program of a fixture, whose stage has the limits `serial`.
fn on_workers(source: &str, serial: &str, parallel: &str) -> String {
    assert!(source.contains(serial));
    source
        .replace(serial, parallel)
        .replace("= stage[", "= parallel_stage[")
        .replace(" stage\n", " parallel_stage\n")
        .replace("StageError", "ParallelStageError")
}

/// A monitoring thread asks whether heaps are supported before any stage
/// exists, then reads the totals while the stage's actors allocate.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn any_thread_reads_the_heap_totals() {
    let source = include_str!("fixtures/actor/heap_monitor.plenty");
    let lines = "(True, (0, 0, 0, 0))\nTrue\nTrue\n(True, (0, 0, 0, 0))\n";
    check_actor_fixture(source, lines);
    check_actor_fixture(&on_workers(source, "(3, 4, 4)", "(3, 4, 4, 3)"), lines);
}

/// 340 actors in four generations hold `str` in every kind of field. Children
/// keep text that their parent's hook passed on, and outlive the parent, which
/// stops, fails, traps or kills them.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn nodes_hold_text_that_outlives_the_actor_it_came_from() {
    let source = include_str!("fixtures/actor/text_nodes.plenty");
    let counts = "340 298 25 17\n0 0\n";
    check_actor_fixture(source, counts);
    check_actor_fixture(&on_workers(source, "(600, 8, 8)", "(600, 8, 8, 4)"), counts);
}

/// An error may name the parent's text: each receiver gets its own copy.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn a_hook_reports_errors_that_name_the_text_of_the_parent() {
    let source = include_str!("fixtures/actor/text_errors.plenty");
    let counts = "3 1 2 0\n0 0\n";
    check_actor_fixture(source, counts);
    check_actor_fixture(&on_workers(source, "(4, 4, 4)", "(4, 4, 4, 3)"), counts);
}

/// A heap too small for the text ends that actor with a memory trap.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn text_that_does_not_fit_the_heap_is_a_memory_trap() {
    let source = include_str!("fixtures/actor/text_memory.plenty");
    let expected = "2 1 0 1 1200 240000\n0 0\n\
                    2 1 0 1 1200 240000\n0 0\n\
                    1 0 0 1 1200 240000\n0 0\n\
                    True 2400\n0 0\n";
    check_actor_fixture(source, expected);
    check_actor_fixture(&on_workers(source, "(4, 4, 4)", "(4, 4, 4, 3)"), expected);
}

/// The error is a union of enums whose variants have two fields, and the chain
/// is nearly as long as the most heaps a process can have.
#[test]
fn a_long_chain_of_parents_fails_one_after_another() {
    let source = include_str!("fixtures/actor/failing_parents.plenty");
    let serial = "stage[Node, i64, Problem](1000, 4, 4)";
    let error = r#"return Err(Fault.Broken(self.depth, f"parent {self.depth}".unwrap()))"#;
    assert!(source.contains(serial) && source.contains(error));
    let parallel = source.replace(serial, "parallel_stage[Node, i64, Problem](1000, 4, 4, 2)");
    let trapping = source.replace(
        error,
        "missing: Option[i64] = Nothing\n            drop(missing.unwrap())",
    );
    for (source, counts, reports) in [
        (source, "1000 1000 0 0 0\n0 0\n", 0),
        (&parallel, "1000 1000 0 0 0\n0 0\n", 0),
        (&trapping, "1000 1 0 0 999\n0 0\n", 999),
    ] {
        let (_dir, executable) = support::build_file(source);
        let output =
            support::output_within(&mut Command::new(executable), &[], Duration::from_secs(30));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), counts);
        assert_eq!(stderr.matches("contained in an actor").count(), reports);
    }
}

#[test]
fn shutdown_ignores_full_mailboxes_is_idempotent_and_allows_stage_reuse() {
    let source = OBSERVED_NODE
        .replace("Mail, stage", "Mail, heaps_live, stage")
        .replace(
            "    BODY",
            r#"    for _ in range(4):
        actors.send(first, 1).unwrap()
    print(actors.stop_actor(first)).unwrap()
    actors.shutdown()
    print(actors.live(), heaps_live(), actors.node(first).is_none()).unwrap()
    actors.shutdown()
    second = actors.start(Node(9, list[i64].new().unwrap()), 65536).unwrap()
    print(actors.node(second).unwrap().count, actors.node(first).is_none()).unwrap()
    actors.shutdown()
    print(actors.stats().stopped, heaps_live()).unwrap()"#,
        );
    let (_dir, executable) = support::build_file(&source);
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "False\n0 0 True\n10 True\n2 0\n"
    );
}

#[test]
fn stage_drop_releases_live_heaps_and_contains_node_destructor_traps() {
    let source = r#"
import std.fs
import std.path
from std.actor import Address, Context, Mail, heaps_live, heap_bytes_used, heap_bytes_committed, stage
from std.net import TcpListener, listen, loopback_v4

def descriptors() -> Result[i64, IoError | OverflowError[i64]]:
    mut count = 0
    for entry in std.fs.entries(std.fs.read_dir(&std.path.from_text("/proc/self/fd")?)?):
        entry?
        count += 1
    Ok(count)

pub class Node:
    pub bad: bool
    pub values: list[i64]
    pub socket: Option[TcpListener]

    def __del__(self) -> ():
        if self.bad:
            absent: Option[i64] = Nothing
            drop(absent.unwrap())

    pub def started(self: &mut Node, context: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        self.values = [1, 2, 3]?
        self.socket = Some(listen(&loopback_v4(0u16), 1).unwrap())
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, AllocError], context: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, AllocError]) -> Result[Option[Node], AllocError]:
        Ok(Nothing)

def main() -> ():
    before = descriptors().unwrap()
    for _ in range(3):
        mut actors = stage[Node, i64, AllocError](2, 2, 1).unwrap()
        first = actors.start(Node(True, list[i64].new().unwrap(), Nothing), 65536).unwrap()
        actors.send(first, 1).unwrap()
        actors.send(first, 2).unwrap()
        drop(actors.start(Node(False, list[i64].new().unwrap(), Nothing), 65536).unwrap())
        drop(actors)
        print(heaps_live(), heap_bytes_used(), heap_bytes_committed(), descriptors().unwrap() == before).unwrap()
"#;
    let (_dir, executable) = support::build_file(source);
    let output = support::output_within(&mut Command::new(executable), &[], Duration::from_secs(5));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(stderr.matches("unwrap on Nothing").count(), 3, "{stderr}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "0 0 0 True\n0 0 0 True\n0 0 0 True\n"
    );
}

#[test]
fn child_exits_follow_prior_messages_without_starving_behind_new_mail() {
    let source = r#"
import observations
from std.actor import Address, Context, Mail, heaps_live, stage
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

pub class Node:
    pub parent: Option[Address]
    pub tag: i64
    pub last_message: i64
    pub exits: i64
    pub address: Option[Address]

    pub def started(self: &mut Node, context: &mut Context[i64, IoError]) -> Result[(), IoError]:
        match self.parent:
            case Some(parent):
                context.send(parent, self.tag).unwrap()
                context.stop()
            case Nothing:
                self.address = Some(context.address())
                context.send(context.address(), -1).unwrap()
                for tag in range(8):
                    drop(context.spawn_isolated(tag, 65536).unwrap())
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, IoError], context: &mut Context[i64, IoError]) -> Result[(), IoError]:
        match mail:
            case Mail.Message(value):
                if value < 0:
                    # Never let the parent's ordinary mailbox empty.
                    context.send(context.address(), -1).unwrap()
                else:
                    self.last_message = value
                    observations.record(f"message {value}".unwrap())
            case Mail.Down(_, tag, _):
                observations.record(f"down {tag} {self.last_message == tag}".unwrap())
                # Only the eight non-restarting children above can exit.
                unchecked:
                    self.exits += 1
                if self.exits == 8:
                    context.stop()
            case _:
                pass
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, IoError]) -> Result[Option[Node], IoError]:
        Ok(Some(Node(self.address, tag, -1, 0, Nothing)))

def main() -> ():
    mut actors = stage[Node, i64, IoError](9, 16, 1).unwrap()
    drop(actors.start(Node(Nothing, -1, -1, 0, Nothing), 65536).unwrap())
    result = actors.run(&deadline_after(&monotonic_now(), &seconds(1)).unwrap(), &CancellationToken().unwrap())
    observations.flush()
    print(result.is_ok(), actors.stats().stopped, heaps_live()).unwrap()
"#;
    let (_dir, executable) = support::build_file(source);
    let output = support::output_within(&mut Command::new(executable), &[], Duration::from_secs(5));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = (0..8)
        .map(|tag| format!("message {tag}\ndown {tag} True\n"))
        .collect::<String>()
        + "True 9 0\n";
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn retired_slots_keep_one_runnable_ticket_when_reused_before_polling() {
    let source = r#"
import observations
from std.actor import Address, Context, Mail, heaps_live, stage
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

@copy
pub enum Fault:
    Failed

pub class Node:
    pub kind: i64

    pub def started(self: &mut Node, context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        context.send(context.address(), 1).unwrap()
        if self.kind == 0:
            context.stop()
        elif self.kind == 1:
            return Err(Fault.Failed)
        elif self.kind == 2:
            empty: Option[i64] = Nothing
            empty.unwrap()
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, Fault], context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        observations.record("observer")
        context.stop()
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, Fault]) -> Result[Option[Node], Fault]:
        Ok(Nothing)

def main() -> ():
    mut actors = stage[Node, i64, Fault](2, 2, 1).unwrap()
    drop(actors.start(Node(-1), 65536).unwrap())
    # Reuse the other slot before the queued observer or retired actors run.
    # Its existing scheduling ticket must not be appended a second time.
    for index in range(128):
        # index is in 0..128; the fixed positive divisor cannot fail.
        mode = unchecked:
            index % 3
        drop(actors.start(Node(mode), 65536).unwrap())
    result = actors.run(&deadline_after(&monotonic_now(), &seconds(1)).unwrap(), &CancellationToken().unwrap())
    stats = actors.stats()
    observations.flush()
    print(result.is_ok(), actors.live(), stats.started, stats.stopped, stats.failed, stats.trapped, heaps_live()).unwrap()
    actors.shutdown()
    # Shutdown discards any remaining retired-slot ticket and its queued flag.
    drop(actors.start(Node(-1), 65536).unwrap())
    again = actors.run(&deadline_after(&monotonic_now(), &seconds(1)).unwrap(), &CancellationToken().unwrap())
    observations.flush()
    print(again.is_ok(), actors.live(), heaps_live()).unwrap()
"#;
    let (_dir, executable) = support::build_file(source);
    let output = support::output_within(&mut Command::new(executable), &[], Duration::from_secs(5));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "observer\nTrue 0 129 44 43 42 0\nobserver\nTrue 0 0\n"
    );
}

fn actor_probe_stdout(source: &str, optimize: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let input = support::write_main(dir.path(), source);
    let executable = dir.path().join("program");
    let options = plenty::CompileOptions {
        optimize,
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&input, &executable, None, &options)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = Command::new(executable).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Exercise the actual private helpers at representation limits without large
/// mailboxes/heaps. Both codegen modes must preserve each opt-out's bounds.
#[test]
fn bounded_ring_and_timer_arithmetic_at_representation_limits() {
    let actor = include_str!("../stdlib/std/actor.plenty");
    let helpers = &actor[actor.find("def ring_at(").unwrap()..];
    let order_down = actor
        .split("    def order_down(")
        .nth(1)
        .unwrap()
        .split("    def accepts(")
        .next()
        .unwrap()
        .replace("StageState[M, E]", "HeapProbe");
    let order_up = actor
        .split("    def order_up(")
        .nth(1)
        .unwrap()
        .split("    def order_down(")
        .next()
        .unwrap()
        .replace("StageState[M, E]", "HeapProbe");
    let timer_error = actor
        .split("@copy\npub enum TimerError:\n")
        .nth(1)
        .unwrap()
        .split("# A request that was not sent")
        .next()
        .unwrap();
    let source = format!(
        r#"@copy
enum TimerError:
{timer_error}
{helpers}
class HeapProbe:
    _order_count: i64
    swapped: bool
    def order_due(self, at: i64) -> u64:
        u64(at)
    def order_swap(self: &mut HeapProbe, a: i64, b: i64) -> ():
        self.swapped = True
    def order_down({order_down}
    def order_up({order_up}
def main() -> Result[(), IoError]:
    mut heap = HeapProbe(i64.MAX, False)
    print("__test_begin_no_allocations__")?
    heap.order_down(9223372036854775806)
    heap.order_down(4611686018427387902)
    heap.order_up(9223372036854775806)
    a = ring_at(0, 1, 1)
    b = ring_at(9223372036854775806, 9223372036854775806, i64.MAX)
    c = ring_at(9223372036854775805, 1, i64.MAX)
    d = ring_at(5, 7, 12)
    e = timer_due(u64.MAX, 0u64).unwrap()
    f = timer_due(u64.MAX, 1u64).is_err()
    g = timer_due(0u64, u64.MAX).unwrap()
    h = request_due(u64.MAX, 1u64)
    i = repeat_due(10u64, 5u64, 14u64)
    j = repeat_due(10u64, 5u64, 15u64)
    k = repeat_due(u64.MAX, 1u64, u64.MAX)
    l = count_event(9223372036854775806)
    m = count_event(i64.MAX)
    n = next_generation(4294967294u32).unwrap()
    o = next_generation(u32.MAX).is_none()
    p = rebase_fence(8u64, 9u64)
    q = rebase_fence(9u64, 9u64)
    r = rebase_fence(u64.MAX, 9u64)
    print("__test_end_no_allocations__")?
    print(a, b, c, d)?
    print(e, f, g, h)?
    print(i, j, k)?
    print(l, m, n, o, p, q, r)?
    print(heap.swapped)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        let actual = actor_probe_stdout(&source, optimize);
        assert_eq!(
            actual,
            "0 9223372036854775805 9223372036854775806 0\n18446744073709551615 True 18446744073709551615 18446744073709551615\n15 20 18446744073709551615\n9223372036854775807 9223372036854775807 4294967295 True 0 0 18446744073709551606\nFalse"
        );
    }
}

#[test]
fn mailbox_rebase_preserves_all_linked_down_fences() {
    let actor = include_str!("../stdlib/std/actor.plenty");
    let (_, state_and_stage) = actor.split_once("class StageState[M, E]:").unwrap();
    let (state, stage) = state_and_stage
        .split_once("pub class Stage[N, M, E]:")
        .unwrap();
    let method = state
        .split("    def rebase_mail(")
        .nth(1)
        .unwrap()
        .split("    def enqueue(")
        .next()
        .unwrap();
    let push = state
        .split("    def push(")
        .nth(1)
        .unwrap()
        .split("    # Rebase every fence")
        .next()
        .unwrap();
    let clear = stage
        .split("    def clear(")
        .nth(1)
        .unwrap()
        .split("    def free(")
        .next()
        .unwrap();
    let unlink = stage
        .split("    def unlink_down(")
        .nth(1)
        .unwrap()
        .split("    # Returns a zombie")
        .next()
        .unwrap();
    let bury = stage
        .split("    def bury(")
        .nth(1)
        .unwrap()
        .split("    def prepare(")
        .next()
        .unwrap();
    let helpers = &actor[actor.find("def ring_at(").unwrap()..];
    let source = format!(
        r#"@copy
enum TimerError:
    Range
    Capacity
@copy
enum Mail[M, E]:
    Message(M)
    Failure(E)
class Payload:
    id: i64
    def __del__(self) -> ():
        print("dropped", self.id).unwrap()
class ProbeMailbox[M, E]:
    mail_read: u64
    mail_written: u64
    down_head: i64
    down_after: u64
    down_next: i64
    items: list[Option[Mail[M, E]]]
    head: i64
    count: i64
    ready: i64
    exit: Option[Payload]
    heap: i64
    zombie: bool
    down_tail: i64
class Stats:
    lost: i64
class StageState[M, E]:
    _boxes: list[ProbeMailbox[M, E]]
    _free: list[i64]
    _stats: Stats
    # This mailbox-only stage has no attached blocking pools or jobs.
    def retire_jobs(self: &mut StageState[M, E], index: i64) -> ():
        pass
    def rebase_mail({method}
    def push({push}
    def enqueue(self: &mut StageState[M, E], index: i64) -> ():
        pass
class Stage[N, M, E]:
    _context: StageState[M, E]
    def clear({clear}
    def unlink_down({unlink}
    def bury({bury}
{helpers}
def child(fence: u64, next: i64, heap: i64, id: i64) -> ProbeMailbox[i64, i64]:
    ProbeMailbox[i64, i64](0u64, 0u64, -1, fence, next, [].unwrap(), 0, 0, 0, Some(Payload(id)), heap, True, -1)
def main() -> Result[(), IoError]:
    # Four linked Down records: past, equal, future, and MAX.
    # The fourth has an exhausted slot; the fifth belongs to another parent.
    mut stage = Stage[i64, i64, i64](StageState[i64, i64]([
        ProbeMailbox[i64, i64](18446744073709551612u64, u64.MAX, 1, 0u64, -1,
            [Some(Mail[i64, i64].Message(1)), Some(Mail[i64, i64].Message(2)), Some(Mail[i64, i64].Message(3)), Nothing].unwrap(), 0, 3, 0, Nothing, 0, False, 4),
        child(7u64, 2, -1, 1),
        child(18446744073709551612u64, 3, -1, 2),
        child(18446744073709551614u64, 4, -1, 3),
        child(u64.MAX, -1, -2, 4),
        child(u64.MAX, -1, -1, 5)].unwrap(), [].unwrap(), Stats(0)))
    print("__test_begin_no_allocations__")?
    stage._context.push(0, Some(Mail[i64, i64].Message(9)))
    print("__test_end_no_allocations__")?
    print(stage._context._boxes[0].mail_read, stage._context._boxes[0].mail_written, stage._context._boxes[0].count)?
    print(stage._context._boxes[1].down_after, stage._context._boxes[2].down_after, stage._context._boxes[3].down_after, stage._context._boxes[4].down_after, stage._context._boxes[5].down_after)?
    # clear is used by both stop and restart; it must drop every owned Down
    # exactly once before reserve resets the counters for reuse.
    stage.clear(0)
    print(stage._context._boxes[0].mail_read, stage._context._boxes[0].mail_written, stage._context._boxes[0].count, stage._context._stats.lost, len(stage._context._free))?
    # A cleared/restarted mailbox can accept more mail without stale fences.
    stage._context.push(0, Some(Mail[i64, i64].Message(10)))
    print(stage._context._boxes[0].mail_read, stage._context._boxes[0].mail_written, stage._context._boxes[0].count, stage._context._boxes[0].down_head)?
    stage.clear(0)
    drop(replace(stage._context._boxes[5].exit, Nothing))
    # Cross MAX-1 -> MAX and then rebase on the following enqueue.
    mut edge = StageState[i64, i64]([ProbeMailbox[i64, i64](18446744073709551614u64, 18446744073709551614u64, -1, 0u64, -1,
        [Nothing, Nothing].unwrap(), 0, 0, 0, Nothing, 0, False, -1)].unwrap(), [].unwrap(), Stats(0))
    edge.push(0, Some(Mail[i64, i64].Message(1)))
    edge.push(0, Some(Mail[i64, i64].Message(2)))
    print(edge._boxes[0].mail_read, edge._boxes[0].mail_written, edge._boxes[0].count)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        let actual = actor_probe_stdout(&source, optimize);
        assert_eq!(
            actual,
            "0 4 4\n0 0 2 3 18446744073709551615\ndropped 1\ndropped 2\ndropped 3\ndropped 4\n4 4 0 4 3\n4 5 1 -1\ndropped 5\n0 2 2"
        );
    }
}

#[test]
fn exhausted_slot_generation_retires_after_zombie_cleanup() {
    let actor = include_str!("../stdlib/std/actor.plenty");
    let free = actor
        .split("    def free(")
        .nth(1)
        .unwrap()
        .split("# Allocates a stage")
        .next()
        .unwrap();
    let bury = actor
        .split("    def bury(")
        .nth(1)
        .unwrap()
        .split("    def prepare(")
        .next()
        .unwrap();
    let generation = actor
        .split("def next_generation(")
        .nth(1)
        .unwrap()
        .split("def rebase_fence(")
        .next()
        .unwrap();
    let source = format!(
        r#"@copy
enum Mail[M, E]:
    Message(M)
    Failure(E)
class ProbeMailbox[M, E]:
    generation: u32
    heap: i64
    pending: bool
    zombie: bool
    down_next: i64
    items: list[Option[Mail[M, E]]]
class StageState[M, E]:
    _boxes: list[ProbeMailbox[M, E]]
    _free: list[i64]
class Stage[N, M, E]:
    _context: StageState[M, E]
    def free({free}
    def bury({bury}
def next_generation({generation}
def main() -> Result[(), IoError]:
    mut stage = Stage[i64, i64, i64](StageState[i64, i64]([
        ProbeMailbox[i64, i64](4294967294u32, 0, False, False, -1, [] .unwrap()),
        ProbeMailbox[i64, i64](u32.MAX, 0, False, True, 7, [] .unwrap()),
        ProbeMailbox[i64, i64](u32.MAX, 0, False, False, -1, [] .unwrap())].unwrap(), [] .unwrap()))
    stage.free(0)
    stage.free(1)
    # The exhausted zombie stays reserved until Down delivery/cleanup.
    print(len(stage._context._free), stage._context._boxes[1].zombie)?
    stage.bury(1)
    stage.free(2)
    print(len(stage._context._free), stage._context._boxes[0].generation, stage._context._boxes[0].heap)?
    print(stage._context._boxes[1].heap, stage._context._boxes[1].zombie, stage._context._boxes[1].down_next, stage._context._boxes[2].heap)?
    Ok(())
"#
    )
    .replace("[] .unwrap()", "[].unwrap()");
    for optimize in [false, true] {
        let actual = actor_probe_stdout(&source, optimize);
        assert_eq!(actual, "1 True\n1 4294967295 -1\n-2 False -1 -2");
    }
}

#[test]
fn timer_record_key_capacity_is_checked_before_mutation() {
    let source = r#"
from std.actor import Address, Context, Mail, stage
pub class Node:
    pub def started(self: &mut Node, context: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        Ok(())
    pub def receive(self: &mut Node, mail: Mail[i64, AllocError], context: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        Ok(())
    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, AllocError]) -> Result[Option[Node], AllocError]:
        Ok(Nothing)

def main() -> Result[(), IoError]:
    mut actors = stage[Node, i64, AllocError](0, 1, 1).unwrap()
    print(str.repr(actors.add_timers(4294967297)).unwrap())?
    print(str.repr(actors.add_timers(i64.MAX)).unwrap())?
    print(actors.add_timers(1).is_ok())?
    Ok(())
"#;
    for optimize in [false, true] {
        assert_eq!(
            actor_probe_stdout(source, optimize),
            "Result[(), AllocError].Err(AllocError.CapacityOverflow)\nResult[(), AllocError].Err(AllocError.CapacityOverflow)\nTrue"
        );
    }
}

#[test]
fn exhausted_clock_generation_unlinks_without_reentering_free_list() {
    let actor = include_str!("../stdlib/std/actor.plenty");
    let free_clock = actor
        .split("    def free_clock(")
        .nth(1)
        .unwrap()
        .split("    # Removes a request")
        .next()
        .unwrap();
    let generation = actor
        .split("def next_generation(")
        .nth(1)
        .unwrap()
        .split("def rebase_fence(")
        .next()
        .unwrap();
    let source = format!(
        r#"class ProbeClock:
    generation: u32
    owner: i64
    owner_prev: i64
    owner_next: i64
    position: i64
    noticed: bool
class ProbeMailbox:
    clocks_head: i64
class StageState[M, E]:
    _clocks: list[ProbeClock]
    _boxes: list[ProbeMailbox]
    _clock_free: i64
    removed: bool
    target_unlinked: bool
    notice_unlinked: bool
    def order_remove(self: &mut StageState[M, E], record: i64) -> ():
        self._clocks[record].position = -1
        self.removed = True
    def unlink_target(self: &mut StageState[M, E], record: i64) -> ():
        self.target_unlinked = True
    def unlink_notice(self: &mut StageState[M, E], record: i64) -> ():
        self._clocks[record].noticed = False
        self.notice_unlinked = True
    def free_clock({free_clock}
def next_generation({generation}
def main() -> Result[(), IoError]:
    mut context = StageState[i64, i64]([
        ProbeClock(u32.MAX, 0, -1, 1, 0, True),
        ProbeClock(4294967294u32, 0, 0, -1, -1, False)].unwrap(),
        [ProbeMailbox(0)].unwrap(), -1, False, False, False)
    print("__test_begin_no_allocations__")?
    context.free_clock(0)
    print("__test_end_no_allocations__")?
    print(context._clocks[0].owner, context._clock_free, context._boxes[0].clocks_head, context._clocks[1].owner_prev, context.removed, context.target_unlinked, context.notice_unlinked)?
    context.free_clock(1)
    print(context._clock_free, context._clocks[1].generation, context._clocks[1].owner, context._boxes[0].clocks_head)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        let actual = actor_probe_stdout(&source, optimize);
        assert_eq!(actual, "-2 -1 1 -1 True True True\n1 4294967295 -1 -1");
    }
}

#[test]
fn affine_arithmetic_error_reaches_parent_and_reclaims_both_heaps() {
    let source = r#"
import observations
from std.actor import Address, Context, Exit, Mail, heaps_live, heap_bytes_used, stage
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

type Fault = OverflowError[i64]
@copy
pub enum Node:
    Parent
    Child(i64)

    pub def started(self: &mut Node, context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match self:
            case Node.Parent:
                drop(context.spawn(0, 65536).unwrap())
            case Node.Child(value):
                *value += 1
        Ok(())

    pub def receive(self: &mut Node, mail: Mail[i64, Fault], context: &mut Context[i64, Fault]) -> Result[(), Fault]:
        match mail:
            case Mail.Down(_, _, Exit.Failed(error)):
                observations.record(f"{error.wrapped}".unwrap())
                context.stop()
            case _:
                pass
        Ok(())

    pub def spawn(self, tag: i64, child: Address, context: &mut Context[i64, Fault]) -> Result[Option[Node], Fault]:
        Ok(Some(Node.Child(i64.MAX)))

def main() -> Result[(), IoError]:
    mut actors = stage[Node, i64, Fault](2, 1, 1).unwrap()
    drop(actors.start(Node.Parent, 65536).unwrap())
    actors.run(&deadline_after(&monotonic_now(), &seconds(2)).unwrap(), &CancellationToken().unwrap()).unwrap()
    observations.flush()
    print(actors.stats().failed, actors.stats().stopped, heaps_live(), heap_bytes_used())?
    Ok(())
"#;
    for optimize in [false, true] {
        assert_eq!(
            actor_probe_stdout(source, optimize),
            "-9223372036854775808\n1 1 0 0"
        );
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_byte_search_keeps_the_checkpoint_and_skips_native_guards() {
    let dump = |name| {
        let result = Command::new(env!("CARGO_BIN_EXE_plenty"))
            .env("PLENTY_CACHE", "off")
            .args([
                "--dump",
                "asm",
                "--dump-filter",
                name,
                "tests/fixtures/kernels/actor_guards.plenty",
                "-o",
                "-",
            ])
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let scan = dump("scan");
    assert!(scan.contains("plenty_actor_checkpoint"), "{scan}");
    assert!(scan.contains("plenty_bytes_find"), "{scan}");
    assert!(!scan.contains("plenty_op_230"), "{scan}");
    assert!(!scan.contains("plenty_actor_native_"), "{scan}");

    // Setting up the stage can allocate and must still guard native calls.
    let main = dump("main");
    let calls: Vec<_> = main
        .lines()
        .filter(|line| support::native_call(line))
        .collect();
    assert!(
        calls
            .iter()
            .any(|line| line.contains("plenty_actor_release")),
        "{main}"
    );
    let mut heap_calls = 0;
    for (index, call) in calls.iter().enumerate() {
        if call.contains("plenty_actor_heap") {
            heap_calls += 1;
            assert!(
                index > 0 && calls[index - 1].contains("plenty_actor_native_enter"),
                "{main}"
            );
            assert!(
                calls
                    .get(index + 1)
                    .is_some_and(|line| line.contains("plenty_actor_native_leave")),
                "{main}"
            );
        }
    }
    assert!(heap_calls > 0, "{main}");
}

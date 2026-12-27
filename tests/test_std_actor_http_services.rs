//! Application services of `std.actor.http.server` over real sockets: actors
//! that every connection can message, on one thread and on several.
mod support;

use super::test_std_actor_http_server::{Server, WAIT, counter, response};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const APP: &str = include_str!("fixtures/actor_http/services.plenty");
const SERIAL: &str = include_str!("fixtures/actor_http/services_serial.plenty");
const PARALLEL: &str = include_str!("fixtures/actor_http/services_parallel.plenty");

fn each_server(settings: &[(&str, &str)], check: impl Fn(Server, bool)) {
    for (driver, parallel) in [(SERIAL, false), (PARALLEL, true)] {
        check(
            Server::start(&format!("{APP}\n{driver}"), settings),
            parallel,
        );
    }
}

fn text(server: &Server, path: &str) -> String {
    let reply = server.ask(path);
    assert_eq!(reply.status, 200, "{path}: {}", server.errors());
    String::from_utf8(reply.body).unwrap()
}

/// A restarted service counts from one again. Its predecessor can still
/// answer until it handles the message that ends it. A question behind that
/// message is lost, and its connection ends unanswered after the response
/// timeout.
fn await_restart(server: &Server, path: &str) {
    let until = Instant::now() + WAIT;
    while server.try_ask(path).is_none_or(|reply| reply.body != b"1") {
        assert!(Instant::now() < until, "service did not restart");
    }
}

fn wait_until_refused(server: &Server) {
    let until = Instant::now() + WAIT;
    loop {
        match std::net::TcpStream::connect(("127.0.0.1", server.port)) {
            Err(_) => return,
            Ok(_) => assert!(Instant::now() < until, "server kept listening"),
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn has(summary: &str, line: &str) -> bool {
    summary.lines().any(|found| found == line)
}

#[test]
fn connections_share_supervised_services() {
    each_server(&[], |server, parallel| {
        for expected in ["1", "2", "3"] {
            assert_eq!(text(&server, "/add/0"), expected);
        }
        assert_eq!(text(&server, "/add/2"), "1");
        // A service can arm timers of its own.
        assert_eq!(text(&server, "/late/1"), "9");
        let summary = server.finish();
        assert_eq!(counter(&summary, "requests"), 5, "{summary}");
        if parallel {
            assert!(has(&summary, "drained True"), "{summary}");
            return;
        }
        for line in [
            "started 0 of 3",
            "started 1 of 3",
            "started 2 of 3",
            "stopping 0 at 3",
            "stopping 1 at 0",
            "stopping 2 at 1",
        ] {
            assert!(has(&summary, line), "{line}: {summary}");
        }
    });
}

#[test]
fn a_failed_or_trapped_service_restarts_at_the_same_address() {
    each_server(&[], |server, _| {
        assert_eq!(text(&server, "/add/0"), "1");
        assert_eq!(text(&server, "/add/0"), "2");
        assert_eq!(text(&server, "/add/1"), "1");
        assert_eq!(text(&server, "/fail/0"), "failed");
        await_restart(&server, "/add/0");
        assert_eq!(text(&server, "/add/0"), "2");
        assert_eq!(text(&server, "/trap/0"), "trapped");
        await_restart(&server, "/add/0");
        // The other services kept their state.
        assert_eq!(text(&server, "/add/1"), "2");
        server.finish();
    });
}

#[test]
fn a_service_learns_that_an_earlier_run_had_started() {
    each_server(&[], |server, _| {
        for service in ["0", "1", "2"] {
            assert_eq!(text(&server, &format!("/restarted/{service}")), "0");
        }
        for failure in ["/fail/1", "/trap/1"] {
            text(&server, "/add/1");
            text(&server, "/add/1");
            text(&server, failure);
            await_restart(&server, "/add/1");
            assert_eq!(text(&server, "/restarted/1"), "1", "{failure}");
            // A restart says nothing about the other services, nor to a
            // connection.
            assert_eq!(text(&server, "/restarted/0"), "0");
            assert_eq!(text(&server, "/restarted/2"), "0");
            assert_eq!(text(&server, "/restarted"), "False");
        }
        server.finish();
    });
}

#[test]
fn exceeding_the_restart_limit_ends_serving() {
    each_server(&[("restarts", "1")], |server, _| {
        assert_eq!(text(&server, "/add/1"), "1");
        text(&server, "/fail/1");
        await_restart(&server, "/add/1");
        text(&server, "/fail/1");
        wait_until_refused(&server);
        let summary = server.finish();
        assert!(summary.contains("ServerError.ServiceStopped"), "{summary}");
    });
}

#[test]
fn a_service_that_cannot_start_admits_no_connection() {
    each_server(&[("refuse", "True")], |server, parallel| {
        wait_until_refused(&server);
        let summary = server.finish();
        assert!(summary.contains("ServerError.ServiceStopped"), "{summary}");
        if !parallel {
            // The first start and both allowed restarts.
            let starts = summary
                .lines()
                .filter(|line| *line == "started 2 of 3")
                .count();
            assert_eq!(starts, 3, "{summary}");
            // None of them had finished starting.
            assert!(!has(&summary, "restarted 2"), "{summary}");
        }
    });
}

#[test]
fn connections_wait_until_slow_services_have_started() {
    each_server(&[("pause_ms", "60u32")], |server, _| {
        assert_eq!(text(&server, "/add/2"), "1");
        server.finish();
    });
}

/// Sends a request whose handler asks service 0 for a count, and answers it
/// with a further count that it asks for once the server drains.
fn hold(server: &Server) -> (BufReader<TcpStream>, i64) {
    let mut client = server.connect();
    let before: i64 = text(server, "/add/0").parse().unwrap();
    write!(client.get_mut(), "GET /hold/0 HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let until = Instant::now() + WAIT;
    let mut asked = 1;
    loop {
        let count: i64 = text(server, "/add/0").parse().unwrap();
        if count == before + asked + 1 {
            return (client, count);
        }
        asked += 1;
        assert!(Instant::now() < until, "the request was not received");
    }
}

#[test]
fn connections_finish_with_services_before_those_stop() {
    each_server(&[], |server, parallel| {
        let (mut client, count) = hold(&server);
        let reading = std::thread::spawn(move || response(&mut client, false));
        let summary = server.finish();
        let reply = reading.join().unwrap();
        assert_eq!(reply.status, 200, "{summary}");
        assert_eq!(reply.body, (count + 1).to_string().as_bytes());
        if parallel {
            assert!(has(&summary, "drained True"), "{summary}");
        } else {
            assert!(
                has(&summary, &format!("stopping 0 at {}", count + 1)),
                "{summary}"
            );
        }
    });
}

/// The harness sets a drain_timeout of two seconds.
const DRAIN: Duration = Duration::from_secs(2);

/// Finishes the server, and returns its report and how long that took.
fn timed_finish(server: Server) -> (String, Duration) {
    let started = Instant::now();
    let summary = server.finish();
    (summary, started.elapsed())
}

#[test]
fn services_stop_though_a_client_lingers() {
    each_server(&[("stopping_ms", "300u32")], |server, parallel| {
        let mut client = server.connect();
        write!(client.get_mut(), "GET /stay/0 HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        // The head shows that service 0 knows the connection.
        client.fill_buf().unwrap();
        let reading = std::thread::spawn(move || response(&mut client, false));
        let (summary, took) = timed_finish(server);
        // Only a service that receives Stopping completes this answer.
        assert_eq!(reading.join().unwrap().body, b"77", "{summary}");
        assert!(took >= DRAIN && took < DRAIN * 2, "{took:?}: {summary}");
        if parallel {
            assert!(has(&summary, "drained False"), "{summary}");
        } else {
            assert!(has(&summary, "stopping 0 at 0"), "{summary}");
        }
    });
}

/// Stops each server while the clients of `shutdown_client.py` are in the
/// state that `mode` names, and returns once every connection ended as it
/// should. The clients keep their own side open until the server has gone.
/// Repeats a stop that takes `limit`, up to twice: a busy machine can delay
/// one, but a client that holds up the server delays each.
fn stop_with_clients(mode: &str, limit: Duration, check: impl Fn(&str)) {
    for secure in ["False", "True"] {
        for driver in [SERIAL, PARALLEL] {
            let mut slow = vec![];
            loop {
                let server = Server::start(&format!("{APP}\n{driver}"), &[("secure", secure)]);
                let (summary, took) = stop_with(server, secure, mode);
                check(&summary);
                if took < limit {
                    break;
                }
                slow.push(took);
                assert!(slow.len() < 3, "TLS={secure}: {slow:?}: {summary}");
            }
        }
    }
}

fn stop_with(server: Server, secure: &str, mode: &str) -> (String, Duration) {
    let mut client = Command::new("python3")
        .args([
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/actor_http/shutdown_client.py"
            ),
            &server.port.to_string(),
            &format!("{}/ca.pem", support::tls_fixtures()),
            secure,
            mode,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(client.stdout.take().unwrap()).lines();
    assert_eq!(lines.next().unwrap().unwrap(), "ready");
    let (summary, took) = timed_finish(server);
    let done = lines.next().map(Result::unwrap);
    assert_eq!(done.as_deref(), Some("done"), "TLS={secure}: {summary}");
    drop(client.stdin.take());
    assert!(client.wait().unwrap().success());
    (summary, took)
}

#[test]
fn idle_connections_do_not_hold_up_shutdown() {
    stop_with_clients("idle", DRAIN / 2, |summary| {
        assert_eq!(counter(summary, "requests"), 12, "{summary}");
    });
}

#[test]
fn a_request_sent_before_the_stop_is_answered() {
    stop_with_clients("sent", Duration::MAX, |summary| {
        assert_eq!(counter(summary, "requests"), 24, "{summary}");
    });
}

#[test]
fn a_request_that_meets_the_stop_is_answered_whole_or_not_at_all() {
    stop_with_clients("racing", Duration::MAX, |_| ());
}

#[test]
fn a_service_that_never_finishes_cannot_hold_up_shutdown() {
    let settings: [(&[(&str, &str)], &str); 2] = [
        // Endless work, so it cannot receive Stopping.
        (&[], "/spin/0"),
        // Endless work on Stopping.
        (&[("stopping_ms", "60000u32")], "/add/0"),
    ];
    for (settings, path) in settings {
        each_server(settings, |server, parallel| {
            text(&server, path);
            let mut lingering = server.connect();
            write!(
                lingering.get_mut(),
                "GET /stay/1 HTTP/1.1\r\nHost: x\r\n\r\n"
            )
            .unwrap();
            lingering.fill_buf().unwrap();
            let (summary, took) = timed_finish(server);
            // Both steps in full, and a second for the process to end.
            let most = DRAIN * 2 + Duration::from_secs(1);
            assert!(took >= DRAIN * 2 && took < most, "{took:?}: {summary}");
            if parallel {
                assert!(has(&summary, "drained False"), "{summary}");
            }
        });
    }
}

#[test]
fn a_service_mailbox_holds_a_burst_that_a_connection_could_not() {
    each_server(&[("mailbox", "1500")], |server, _| {
        let accepted: i64 = text(&server, "/burst/1").parse().unwrap();
        assert!((1500..=2000).contains(&accepted), "{accepted}");
        server.finish();
    });
}

#[test]
fn a_connection_mailbox_holds_a_burst_from_a_service() {
    for size in ["16", "1500"] {
        each_server(&[("connection_mailbox", size)], |server, parallel| {
            let accepted: i64 = text(&server, "/flood/1").parse().unwrap();
            let size: i64 = size.parse().unwrap();
            assert!((size..=2000).contains(&accepted), "{size} {accepted}");
            // On several threads the connection can keep up with the service.
            if size == 16 && !parallel {
                assert!(accepted < 1500, "{accepted}");
            }
            server.finish();
        });
    }
}

#[test]
fn service_counts_and_limits_are_checked() {
    for (setting, value) in [
        ("services", "17"),
        ("services", "-1"),
        ("restarts", "-1"),
        ("mailbox", "65537"),
        ("connection_mailbox", "65537"),
    ] {
        each_server(&[(setting, value)], |server, _| {
            let summary = server.finish();
            assert!(summary.contains("ServerError.InvalidConfig"), "{summary}");
        });
    }
    for count in ["0", "16"] {
        each_server(&[("services", count), ("pooled", "True")], |server, _| {
            assert_eq!(text(&server, "/pool"), "True");
            if count == "16" {
                assert_eq!(text(&server, "/add/15"), "1");
            }
            server.finish();
        });
    }
}

#[test]
fn tls_connections_share_services() {
    each_server(&[("secure", "True")], |server, _| {
        let output = Command::new("python3")
            .args([
                "-c",
                r#"import http.client, ssl, sys
ctx = ssl.create_default_context(cafile=sys.argv[2])
for expected in (b'1', b'2', b'3'):
    c = http.client.HTTPSConnection('localhost', int(sys.argv[1]), context=ctx, timeout=8)
    c.request('GET', '/add/1', headers={'Connection': 'close'})
    assert c.getresponse().read() == expected
"#,
                &server.port.to_string(),
                &format!("{}/ca.pem", support::tls_fixtures()),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stderr),
            server.errors()
        );
        server.finish();
    });
}

#[test]
fn keep_alive_connections_use_one_service_in_turn() {
    each_server(&[], |server, _| {
        let mut clients = [server.connect(), server.connect(), server.connect()];
        let mut expected = 0;
        for _ in 0..5 {
            for client in &mut clients {
                expected += 1;
                write!(client.get_mut(), "GET /add/0 HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                assert_eq!(
                    response(client, false).body,
                    expected.to_string().as_bytes()
                );
            }
        }
        drop(clients);
        server.finish();
    });
}

/// As `each_server`, serving a value with settings in place of functions.
fn each_application(settings: &[(&str, &str)], check: impl Fn(Server)) {
    const VALUE: &str = include_str!("fixtures/actor_http/services_application.plenty");
    for driver in [SERIAL, PARALLEL] {
        let driver = driver
            .replace("serve_with_services", "serve_application")
            .replace("counter, connect,", "settled(),")
            .replace("attached):", "attached, Nothing):");
        check(Server::start(
            &format!("{APP}\n{VALUE}\n{driver}"),
            settings,
        ));
    }
}

#[test]
fn an_application_value_settles_each_connection_service_and_restart() {
    each_application(&[], |server| {
        for _ in 0..3 {
            assert_eq!(text(&server, "/greeting"), "hello");
        }
        // A service starts counting at the length of the greeting.
        assert_eq!(text(&server, "/add/1"), "6");
        assert_eq!(text(&server, "/add/1"), "7");
        text(&server, "/trap/1");
        let until = Instant::now() + WAIT;
        while text(&server, "/add/1") != "6" {
            assert!(Instant::now() < until, "service did not restart");
        }
        assert_eq!(text(&server, "/greeting"), "hello");
        let summary = server.finish();
        assert_eq!(counter(&summary, "heaps"), 0, "{summary}");
    });
}

#[test]
fn a_service_the_application_cannot_build_ends_serving() {
    each_application(&[("refuse", "True")], |server| {
        wait_until_refused(&server);
        let summary = server.finish();
        assert!(summary.contains("ServerError.ServiceStopped"), "{summary}");
    });
}

/// The framework's `/outlive` job waits for the file `release`.
fn two_pools(workers: i64, release: &str) -> Server {
    const PROGRAM: &str = include_str!("fixtures/actor_http/two_pools.plenty");
    let program = PROGRAM
        .replace(
            "const workers: i64 = 0",
            &format!("const workers: i64 = {workers}"),
        )
        .replace("RELEASE\"", &format!("{release}\""));
    Server::start_program(&program)
}

fn each_pair_of_pools(check: impl Fn(Server)) {
    for workers in [0, 2] {
        check(two_pools(workers, "never"));
    }
}

#[test]
fn a_framework_and_its_application_each_use_their_pool() {
    each_pair_of_pools(|server| {
        for _ in 0..3 {
            assert_eq!(text(&server, "/compute"), "computed");
            assert_eq!(text(&server, "/warn"), "done");
        }
        assert_eq!(server.errors(), "warned\n".repeat(3));
        let summary = server.finish();
        assert!(has(&summary, "pool_idle True"), "{summary}");
        assert!(has(&summary, "own_pool_idle True"), "{summary}");
    });
}

#[test]
fn shutdown_cancels_an_outstanding_job_of_the_framework() {
    each_pair_of_pools(|server| {
        assert_eq!(text(&server, "/hang"), "done");
        let until = Instant::now() + WAIT;
        while server.errors() != "hanging\n" {
            assert!(Instant::now() < until, "job did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The application's pool is not held up.
        assert_eq!(text(&server, "/compute"), "computed");
        let summary = server.finish();
        assert!(has(&summary, "pool_idle True"), "{summary}");
        // Within 5 s, though the job had a minute.
        assert!(has(&summary, "own_pool_idle True"), "{summary}");
    });
}

/// Asks the current instance, which answers "-1" while it has a job.
fn await_operator(server: &Server, path: &str) {
    assert_eq!(text(server, path), "sent");
    let until = Instant::now() + WAIT;
    while matches!(text(server, "/strays").as_str(), "-1" | "no answer") {
        assert!(Instant::now() < until, "service did not restart");
    }
}

fn await_errors(server: &Server, expected: &str) {
    let until = Instant::now() + WAIT;
    while !server.errors().ends_with(expected) {
        assert!(Instant::now() < until, "{expected}: {}", server.errors());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The job of a service that restarted ends late, on a pool with one thread.
#[test]
fn a_restarted_service_hears_nothing_of_its_predecessors_job() {
    for end in ["/fail", "/trap"] {
        for workers in [0, 2] {
            let dir = tempfile::tempdir().unwrap();
            let release = dir.path().join("release");
            let server = two_pools(workers, release.to_str().unwrap());
            assert_eq!(text(&server, "/outlive"), "done");
            await_errors(&server, "outliving\n");
            await_operator(&server, end);
            // The new instance's job waits for the thread.
            let mut waiting = server.connect();
            write!(
                waiting.get_mut(),
                "GET /warn HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let until = Instant::now() + WAIT;
            while text(&server, "/strays") != "-1" {
                assert!(Instant::now() < until, "the job was not submitted");
            }
            assert!(!server.errors().contains("outlived"));
            std::fs::write(&release, "").unwrap();
            assert_eq!(response(&mut waiting, false).body, b"done");
            assert_eq!(text(&server, "/strays"), "0", "{end}, {workers} workers");
            for _ in 0..6 {
                assert_eq!(text(&server, "/warn"), "done");
            }
            assert_eq!(text(&server, "/compute"), "computed");
            assert_eq!(text(&server, "/strays"), "0", "{end}, {workers} workers");
            let summary = server.finish();
            assert!(has(&summary, "own_pool_idle True"), "{summary}");
            assert_eq!(counter(&summary, "heaps"), 0, "{summary}");
        }
    }
}

/// Jobs with a minute to run end with the service that asked for them.
#[test]
fn a_restart_cancels_the_jobs_of_the_service() {
    for end in ["/fail", "/trap"] {
        each_pair_of_pools(|server| {
            assert_eq!(text(&server, "/hang"), "done");
            await_errors(&server, "hanging\n");
            await_operator(&server, end);
            // The pool has one thread.
            assert_eq!(text(&server, "/warn"), "done");
            // Another job is outstanding when the restarted service stops.
            assert_eq!(text(&server, "/hang"), "done");
            await_errors(&server, "hanging\n");
            let (summary, took) = timed_finish(server);
            assert!(has(&summary, "own_pool_idle True"), "{summary}");
            // A job that kept its service would take the drain_timeout of
            // 5 seconds that this server has.
            assert!(took < Duration::from_secs(5), "{took:?}: {summary}");
            assert_eq!(counter(&summary, "heaps"), 0, "{summary}");
        });
    }
}

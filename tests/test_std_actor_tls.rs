//! `std.actor.tls`: TLS connections for actors over real loopback sockets,
//! with actor clients and an actor server in separate programs. See
//! book/src/design/stdlib/actor-tls.md.
mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

/// A TLS echo server whose limits each test sets; see the fixture's header.
const SERVER: &str = include_str!("fixtures/actor/tls_server.plenty");

/// Actor clients that send a pattern and check its echo.
const CLIENT: &str = include_str!("fixtures/actor/tls_client.plenty");

/// Replaces each `const NAME: TYPE = VALUE` line named in `settings`, and
/// the certificate directory.
fn configured(source: &str, settings: &[(&str, &str)]) -> String {
    let mut text = source.replace("FIXTURES", &support::tls_fixtures());
    for (name, value) in settings {
        let start = text
            .find(&format!("const {name}: "))
            .unwrap_or_else(|| panic!("no constant {name}"));
        let end = start + text[start..].find('\n').unwrap();
        let kind = text[start..end]
            .split(": ")
            .nth(1)
            .unwrap()
            .split(" = ")
            .next()
            .unwrap()
            .to_string();
        text.replace_range(start..end, &format!("const {name}: {kind} = {value}"));
    }
    text
}

struct Server {
    child: Child,
    lines: BufReader<ChildStdout>,
    port: u16,
    _dir: tempfile::TempDir,
}

impl Server {
    fn start(settings: &[(&str, &str)]) -> Server {
        let (dir, executable) = support::build_file(&configured(SERVER, settings));
        let mut child = Command::new(executable)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap());
        let mut port = String::new();
        lines.read_line(&mut port).unwrap();
        let port = port.trim().parse().unwrap();
        Server {
            child,
            lines,
            port,
            _dir: dir,
        }
    }

    /// Runs the client fixture against this server and returns its summary.
    fn clients(&self, settings: &[(&str, &str)]) -> String {
        let port = format!("{}u16", self.port);
        let mut all = vec![("port", port.as_str())];
        all.extend_from_slice(settings);
        let (_dir, executable) = support::build_file(&configured(CLIENT, &all));
        let output = Command::new(executable)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success(),
            "{:?}: {stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        stdout
    }

    /// Waits for exit and returns the counter lines and stderr.
    fn finish(mut self) -> (String, String) {
        let mut summary = String::new();
        self.lines.read_to_string(&mut summary).unwrap();
        let mut stderr = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        let status = self.child.wait().unwrap();
        assert!(status.success(), "{status:?}: {stderr}");
        (summary, stderr)
    }
}

/// The value printed after `name` on its own line.
fn counter(summary: &str, name: &str) -> i64 {
    summary
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{name} ")))
        .unwrap_or_else(|| panic!("no {name} in {summary}"))
        .parse()
        .unwrap()
}

/// The stage ended with every heap discarded.
fn assert_clean(summary: &str, started: usize) {
    let stats = summary.lines().last().unwrap();
    assert!(
        stats.starts_with(&format!("std.actor.Stats(started={started},")),
        "{summary}"
    );
    assert!(stats.ends_with("lost=0) 0 0"), "{summary}");
}

#[test]
fn actor_clients_and_an_actor_server_exchange_data_and_close_cleanly() {
    let server = Server::start(&[("connections", "2")]);
    let clients = server.clients(&[]);
    assert_eq!(counter(&clients, "matched"), 2, "{clients}");
    assert_clean(&clients, 3);
    let (summary, _) = server.finish();
    for name in ["trapped", "truncated", "rejected", "failed"] {
        assert_eq!(counter(&summary, name), 0, "{summary}");
    }
    // The session, its buffers and the connection, once established.
    let used = counter(&summary, "used");
    assert!(used > 0 && used < 32768, "{summary}");
    assert_clean(&summary, 3);
}

#[test]
fn small_buffers_split_records_and_handshake_flights() {
    // 100 bytes of output holds 68 bytes of plaintext per write; a 64-byte
    // input takes part of a record per read. Forwarding one plaintext byte
    // at a time leaves an overlapping tail to compact before decrypting more.
    let server = Server::start(&[
        ("connections", "3"),
        ("input_size", "64"),
        ("output_size", "100"),
        ("plain_size", "7"),
        ("forward_chunk", "1"),
    ]);
    let clients = server.clients(&[
        ("clients", "3"),
        ("payload", "20000"),
        ("chunk", "13"),
        ("input_size", "50"),
        ("output_size", "64"),
        ("plain_size", "5"),
    ]);
    assert_eq!(counter(&clients, "matched"), 3, "{clients}");
    let (summary, _) = server.finish();
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    assert_clean(&summary, 4);
}

#[test]
fn a_trapping_connection_leaves_the_others_running() {
    let server = Server::start(&[("connections", "2")]);
    let clients = server.clients(&[("mode", "1")]);
    assert_eq!(counter(&clients, "matched"), 1, "{clients}");
    // The trapped actor's socket closes without close_notify.
    assert_eq!(
        counter(&clients, "truncated") + counter(&clients, "cut"),
        1,
        "{clients}"
    );
    let (summary, stderr) = server.finish();
    assert_eq!(counter(&summary, "trapped"), 1, "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    assert!(stderr.contains("its heap is discarded"), "{stderr}");
    assert_clean(&summary, 3);
}

#[test]
fn an_untrusted_certificate_fails_both_sides() {
    let server = Server::start(&[("connections", "1")]);
    let clients = server.clients(&[("clients", "1"), ("roots", "\"other-ca.pem\"")]);
    assert_eq!(counter(&clients, "untrusted"), 1, "{clients}");
    assert_clean(&clients, 2);
    let (summary, _) = server.finish();
    assert_eq!(counter(&summary, "rejected"), 1, "{summary}");
    assert_clean(&summary, 2);
}

#[test]
fn a_certificate_for_another_name_fails() {
    let server = Server::start(&[("connections", "1")]);
    let clients = server.clients(&[("clients", "1"), ("server_name", "\"example.com\"")]);
    assert_eq!(counter(&clients, "wrong_host"), 1, "{clients}");
    let (summary, _) = server.finish();
    assert_eq!(counter(&summary, "rejected"), 1, "{summary}");
    assert_clean(&summary, 2);
}

#[test]
fn a_peer_that_closes_without_close_notify_fails_its_connection() {
    let server = Server::start(&[("connections", "2")]);
    let clients = server.clients(&[("mode", "2")]);
    assert_eq!(counter(&clients, "matched"), 2, "{clients}");
    let (summary, _) = server.finish();
    // Unread input turns the close into a reset; otherwise it is Truncated.
    assert_eq!(
        counter(&summary, "truncated") + counter(&summary, "failed"),
        2,
        "{summary}"
    );
    assert_clean(&summary, 3);
}

#[test]
fn plaintext_and_abandoned_handshakes_do_not_affect_a_real_client() {
    let server = Server::start(&[("connections", "3")]);
    let mut plain = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    plain
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    plain.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    // The server answers with an alert or nothing, then closes.
    let mut rest = Vec::new();
    drop(plain.read_to_end(&mut rest));
    drop(TcpStream::connect(("127.0.0.1", server.port)).unwrap());
    let clients = server.clients(&[("clients", "1")]);
    assert_eq!(counter(&clients, "matched"), 1, "{clients}");
    let (summary, _) = server.finish();
    assert_eq!(
        counter(&summary, "truncated")
            + counter(&summary, "failed")
            + counter(&summary, "rejected"),
        2,
        "{summary}"
    );
    assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
    assert_clean(&summary, 4);
}

#[test]
fn rustls_exhausting_a_connection_heap_traps_only_that_actor() {
    // A full-size record makes rustls grow its record buffer to 32 KiB,
    // beyond what remains after the session and its local configuration.
    // Allow configuration/key construction first: exhaustion in an ordinary
    // spawn hook would instead propagate to its parent by contract.
    let server = Server::start(&[("connections", "2"), ("heap", "65536")]);
    let clients = server.clients(&[("chunk", "16384"), ("output_size", "65536")]);
    assert_eq!(
        counter(&clients, "truncated") + counter(&clients, "cut"),
        2,
        "{clients}"
    );
    let (summary, stderr) = server.finish();
    assert_eq!(counter(&summary, "trapped"), 2, "{summary}");
    assert!(stderr.contains("memory allocation"), "{stderr}");
    assert_clean(&summary, 3);
}

/// The embedded allocation-check runtime verifies process-heap allocations at
/// exit as well as the fixture's actor-heap counters. The old implementation
/// passed the latter while leaking every configuration referenced by a trap.
#[test]
fn fresh_tls_configuration_generations_are_released_after_actor_traps() {
    rotation_case(&[]);
}

#[test]
fn heap_local_tls_sessions_also_drop_normally() {
    rotation_case(&[("mode", "1")]);
}

#[test]
fn tls_configuration_materialization_oom_is_contained_without_foreign_leases() {
    rotation_case(&[("mode", "2"), ("child_heap", "4096")]);
}

#[test]
fn actor_created_tls_configuration_handles_die_with_their_heap() {
    rotation_case(&[("mode", "3")]);
}

#[test]
fn heap_local_tls_recipes_preserve_mutual_authentication_alpn_and_policy() {
    rotation_case(&[("mode", "4")]);
}

#[test]
fn child_tls_handshake_outlives_its_parent_heap_configuration() {
    rotation_case(&[("mode", "5")]);
}

fn rotation_case(settings: &[(&str, &str)]) {
    // The configuration and session handles are still constructed in the
    // actor's heap. Only the certificate file reads move to compile time.
    let dir = tempfile::tempdir().unwrap();
    let certs = dir.path().join("certs");
    std::fs::create_dir(&certs).unwrap();
    for entry in std::fs::read_dir(support::tls_fixtures()).unwrap() {
        let entry = entry.unwrap();
        if matches!(
            entry.path().extension().and_then(|ext| ext.to_str()),
            Some("pem" | "key")
        ) {
            std::fs::copy(entry.path(), certs.join(entry.file_name())).unwrap();
        }
    }
    let source = configured(include_str!("fixtures/actor/tls_rotation.plenty"), settings);
    let executable = support::compile_file(dir.path(), &source);
    let output =
        support::output_within(&mut Command::new(executable), &[], Duration::from_secs(30));
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "clean 100\n");
    if settings.contains(&("mode", "1")) || settings.contains(&("mode", "5")) {
        assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            stderr.matches("contained in an actor").count(),
            100,
            "{stderr}"
        );
        if !settings.contains(&("mode", "2")) {
            assert_eq!(stderr.matches("unwrap on Nothing").count(), 100, "{stderr}");
        }
    }
}

#[test]
fn plaintext_room_does_not_overflow_when_rounding_record_counts() {
    let tls = include_str!("../stdlib/std/actor/tls.plenty");
    let constants = tls
        .split("const record_overhead:")
        .nth(1)
        .unwrap()
        .split("# One TLS connection")
        .next()
        .unwrap();
    let helper = &tls[tls.find("def plaintext_room(").unwrap()..];
    let source = format!(
        r#"const record_overhead:{constants}
{helper}
def main() -> Result[(), IoError]:
    print("__test_begin_no_allocations__")?
    a = plaintext_room(0)
    b = plaintext_room(31)
    c = plaintext_room(32)
    d = plaintext_room(33)
    e = plaintext_room(16384)
    f = plaintext_room(16385)
    g = plaintext_room(i64.MAX)
    print("__test_end_no_allocations__")?
    print(a, b, c, d, e, f, g)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("main.plenty");
        let executable = dir.path().join("program");
        std::fs::write(&input, &source).unwrap();
        let options = plenty::CompileOptions {
            optimize,
            test_hooks: true,
            ..Default::default()
        };
        plenty::compile_file_to_executable_with_options(&input, &executable, None, &options)
            .unwrap_or_else(|error| panic!("{source}\n{error}"));
        let output = Command::new(executable).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let actual = stdout
            .lines()
            .filter(|line| !line.starts_with("__test_"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(actual, "0 0 0 1 16352 16321 9205357638345293823");
    }
}

//! Real socket qualification for the independent actor HTTP server. Each
//! process binds port zero; all socket and process waits have finite bounds.
mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub(super) const COMMON: &str = include_str!("fixtures/actor_http/common.plenty");
const SIMPLE: &str = include_str!("fixtures/actor_http/simple.plenty");
const EVENTS: &str = include_str!("fixtures/actor_http/events.plenty");
pub(super) const WAIT: Duration = Duration::from_secs(8);

pub(super) struct Server {
    child: Child,
    lines: Receiver<String>,
    pub(super) port: u16,
    stderr: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

impl Server {
    pub(super) fn start(handler: &str, settings: &[(&str, &str)]) -> Self {
        Self::start_program(&Self::source(handler, settings))
    }

    fn source(handler: &str, settings: &[(&str, &str)]) -> String {
        let mut source =
            format!("{COMMON}\n{handler}").replace("FIXTURES", &support::tls_fixtures());
        for (name, value) in settings {
            let start = source.find(&format!("const {name}: ")).unwrap();
            let end = start + source[start..].find('\n').unwrap();
            let equal = start + source[start..end].find(" = ").unwrap();
            source.replace_range(equal + 3..end, value);
        }
        source
    }

    pub(super) fn start_program(source: &str) -> Self {
        Self::start_command(source, |executable, stderr| {
            let mut command = Command::new(executable);
            command.stderr(stderr);
            command
        })
    }

    /// `make` gets the executable and the file that `errors` reads.
    pub(super) fn start_command(
        source: &str,
        make: impl FnOnce(&std::path::Path, std::fs::File) -> Command,
    ) -> Self {
        Self::start_in(tempfile::tempdir().unwrap(), source, make)
    }

    /// `dir` can hold modules that the program imports.
    pub(super) fn start_in(
        dir: tempfile::TempDir,
        source: &str,
        make: impl FnOnce(&std::path::Path, std::fs::File) -> Command,
    ) -> Self {
        let executable = support::compile_file(dir.path(), source);
        let stderr = dir.path().join("stderr");
        let mut child = make(executable.as_ref(), std::fs::File::create(&stderr).unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = child.stdout.take().unwrap();
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if sender.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        // Install the kill-on-drop guard before any fallible startup wait.
        let mut server = Self {
            child,
            lines,
            port: 0,
            stderr,
            _dir: dir,
        };
        server.port = server
            .lines
            .recv_timeout(WAIT)
            .unwrap_or_else(|error| panic!("server startup: {error}: {}", server.errors()))
            .parse()
            .unwrap();
        server
    }

    fn wait_for_state(&self, minimum: u64) -> i64 {
        let until = Instant::now() + WAIT;
        let mut attempts = 0;
        loop {
            attempts += 1;
            let reply = self.ask("/state");
            let state: u64 = std::str::from_utf8(&reply.body).unwrap().parse().unwrap();
            if state >= minimum {
                return attempts;
            }
            assert!(Instant::now() < until, "stage remained in state {state}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(super) fn errors(&self) -> String {
        std::fs::read_to_string(&self.stderr).unwrap()
    }

    pub(super) fn connect(&self) -> BufReader<TcpStream> {
        connect(self.port)
    }

    pub(super) fn ask(&self, path: &str) -> Reply {
        self.try_ask(path)
            .unwrap_or_else(|| panic!("connection refused: {}", self.errors()))
    }

    /// `None` when the server refuses the connection by closing it
    /// before any response.
    pub(super) fn try_ask(&self, path: &str) -> Option<Reply> {
        let mut client = self.connect();
        // A refused connection may be reset before the request is written.
        write!(
            client.get_mut(),
            "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        match client.fill_buf() {
            Ok([]) => return None,
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => return None,
            Err(error) => panic!("reading response: {error}: {}", self.errors()),
        }
        let reply = response(&mut client, false);
        closed(&mut client);
        Some(reply)
    }

    pub(super) fn finish(mut self) -> String {
        // Also releases the stdin thread if /stop already drained the server.
        let _ = self.child.stdin.take().unwrap().write_all(b"x");
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "server did not drain: {}",
                self.errors()
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let summary = self.lines.iter().collect::<Vec<_>>().join("\n");
        assert!(status.success(), "{status}: {summary}\n{}", self.errors());
        assert_eq!(counter(&summary, "heaps"), 0, "{summary}");
        assert_eq!(counter(&summary, "heap_bytes"), 0, "{summary}");
        summary
    }

    #[cfg(target_os = "linux")]
    fn fds(&self) -> usize {
        std::fs::read_dir(format!("/proc/{}/fd", self.child.id()))
            .unwrap()
            .count()
    }
}

fn connect(port: u16) -> BufReader<TcpStream> {
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.set_write_timeout(Some(WAIT)).unwrap();
    stream.set_nodelay(true).unwrap();
    BufReader::new(stream)
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug)]
pub(super) struct Reply {
    pub(super) status: u16,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Vec<u8>,
}

impl Reply {
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub(super) fn response(client: &mut BufReader<TcpStream>, head: bool) -> Reply {
    let mut line = String::new();
    client.read_line(&mut line).unwrap();
    let status = line
        .split_whitespace()
        .nth(1)
        .unwrap_or_else(|| panic!("missing HTTP status: {line:?}"))
        .parse()
        .unwrap();
    let mut reply = Reply {
        status,
        headers: vec![],
        body: vec![],
    };
    loop {
        line.clear();
        assert_ne!(client.read_line(&mut line).unwrap(), 0, "truncated head");
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.trim_end().split_once(':').unwrap();
        reply
            .headers
            .push((name.to_string(), value.trim().to_string()));
    }
    if head || status < 200 || status == 204 || status == 304 {
        return reply;
    }
    if reply.header("transfer-encoding") == Some("chunked") {
        loop {
            line.clear();
            client.read_line(&mut line).unwrap();
            let count = usize::from_str_radix(line.trim(), 16).unwrap();
            if count == 0 {
                line.clear();
                client.read_line(&mut line).unwrap();
                assert_eq!(line, "\r\n");
                break;
            }
            assert!(reply.body.len() + count <= 16 * 1024 * 1024);
            let at = reply.body.len();
            reply.body.resize(at + count, 0);
            client.read_exact(&mut reply.body[at..]).unwrap();
            let mut crlf = [0; 2];
            client.read_exact(&mut crlf).unwrap();
            assert_eq!(&crlf, b"\r\n");
        }
    } else {
        let count: usize = reply.header("content-length").unwrap().parse().unwrap();
        assert!(count <= 16 * 1024 * 1024);
        reply.body.resize(count, 0);
        client.read_exact(&mut reply.body).unwrap();
    }
    reply
}

pub(super) fn closed(client: &mut BufReader<TcpStream>) {
    let mut byte = [0];
    match client.read(&mut byte) {
        Ok(0) => (),
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => (),
        other => panic!("expected closed connection, got {other:?}"),
    }
}

pub(super) fn counter(summary: &str, name: &str) -> i64 {
    summary
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{name} ")))
        .unwrap_or_else(|| panic!("missing {name}: {summary}"))
        .parse()
        .unwrap()
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_http_serves_peers_and_drains_a_spinning_connection() {
    let server = Server::start(SIMPLE, &[("short_actor_turns", "True")]);
    let mut busy = server.connect();
    busy.get_mut()
        .write_all(b"GET /spin HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    server.wait_for_state(1);
    assert_eq!(server.ask("/count").body, b"1");
    assert_eq!(server.ask("/stop").body, b"stopping");
    let summary = server.finish();
    assert_eq!(counter(&summary, "heaps"), 0);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_pipeline_head_chunked_trailers_and_continue() {
    let server = Server::start(SIMPLE, &[]);
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(b"HEAD / HTTP/1.1\r\nHost: x\r\n\r\nGET /count HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let head = response(&mut client, true);
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some("4"));
    assert_eq!(response(&mut client, false).body, b"2");
    client
        .get_mut()
        .write_all(
            b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
        )
        .unwrap();
    assert_eq!(response(&mut client, false).status, 100);
    client.get_mut().write_all(b"hello").unwrap();
    assert_eq!(response(&mut client, false).body, b"hello");
    // One-byte writes cross chunk-size, extension, data and trailer boundaries.
    let chunked = b"POST /trailers HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3;x=y\r\nabc\r\n0\r\nX-Trace: yes\r\n\r\n";
    for byte in chunked {
        client.get_mut().write_all(&[*byte]).unwrap();
    }
    assert_eq!(response(&mut client, false).body, b"X-Trace:yes;");
    drop(client);
    assert_eq!(server.ask("/stop").body, b"stopping");
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 5);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_malformed_and_oversized_requests_are_refused_without_traps() {
    let server = Server::start(SIMPLE, &[]);
    for (request, expected) in [
        ("GET / HTTP/1.1\r\n\r\n", 400),
        (
            "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n",
            400,
        ),
        (
            "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 65537\r\n\r\n",
            413,
        ),
        (
            "POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nZ\r\n",
            400,
        ),
    ] {
        let mut client = server.connect();
        client.get_mut().write_all(request.as_bytes()).unwrap();
        client.get_mut().shutdown(Shutdown::Write).unwrap();
        assert_eq!(response(&mut client, false).status, expected, "{request:?}");
        closed(&mut client);
    }
    assert_eq!(server.ask("/").body, b"home");
    let summary = server.finish();
    assert_eq!(counter(&summary, "trapped"), 0);
    assert_eq!(counter(&summary, "protocol_errors"), 4);
}

#[test]
fn actor_http_repeated_traps_oom_and_handler_errors_preserve_admission() {
    let server = Server::start(SIMPLE, &[]);
    assert_eq!(server.ask("/").status, 200);
    #[cfg(target_os = "linux")]
    let before = server.fds();
    for _ in 0..12 {
        for path in ["/trap", "/oom"] {
            let mut client = server.connect();
            write!(client.get_mut(), "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            closed(&mut client);
        }
        assert_eq!(server.ask("/error").status, 500);
        assert_eq!(server.ask("/").body, b"home");
    }
    #[cfg(target_os = "linux")]
    {
        // Down notification may be queued after the peer observes EOF.
        let deadline = Instant::now() + Duration::from_secs(2);
        while server.fds() > before && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            server.fds() <= before,
            "socket descriptors leaked across traps"
        );
    }
    let summary = server.finish();
    assert_eq!(counter(&summary, "trapped"), 24, "{summary}");
}

#[test]
fn actor_http_factory_errors_are_contained_and_cancel_drains() {
    let server = Server::start(SIMPLE, &[("factory_fails", "True")]);
    for _ in 0..12 {
        let mut client = server.connect();
        client
            .get_mut()
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        closed(&mut client);
    }
    let summary = server.finish();
    assert_eq!(counter(&summary, "trapped"), 0);
    assert!(counter(&summary, "failed") >= 12, "{summary}");
}

#[test]
fn actor_http_capacity_and_slow_head_body_expiry_allow_recovery() {
    // The 2 s timeouts plus the 2 s close linger after each 408 bound how
    // long both slots stay held: #3 must be refused within about 4 s of
    // `first` being accepted.
    let server = Server::start(SIMPLE, &[("capacity", "2"), ("timeout_ms", "2000u32")]);
    let mut first = server.connect();
    first
        .get_mut()
        .write_all(b"GET / HTTP/1.1\r\nHost:")
        .unwrap();
    // Admission accepts in listen-queue order, so the response to the request
    // pipelined ahead of `second`'s slow body proves both connections hold a
    // slot before #3 opens. Its slow bytes arrive in the same write, so no
    // idle gap precedes them.
    let mut second = server.connect();
    second
        .get_mut()
        .write_all(
            b"GET / HTTP/1.1\r\nHost: x\r\n\r\n\
              POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nx",
        )
        .unwrap();
    assert_eq!(response(&mut second, false).body, b"home");
    let mut refused = server.connect();
    refused
        .get_mut()
        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    closed(&mut refused);
    assert_eq!(response(&mut first, false).status, 408);
    assert_eq!(response(&mut second, false).status, 408);
    drop(first);
    drop(second);
    // Slots are freed when the acceptor handles each child's Down mail, which
    // a client cannot observe; retry admission until a connection is served.
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(reply) = server.try_ask("/") {
            assert_eq!(reply.body, b"home");
            break;
        }
        assert!(Instant::now() < deadline, "no slot freed after expiry");
        std::thread::sleep(Duration::from_millis(10));
    }
    let summary = server.finish();
    assert!(counter(&summary, "rejected") >= 1, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 0);
}

/// The longest Duration must not overflow the clock. Each phase is held for a
/// while with its timer running.
#[test]
fn actor_http_longest_timeouts_never_expire() {
    let pause = || std::thread::sleep(Duration::from_millis(50));
    let server = Server::start(SIMPLE, &[("unlimited", "True")]);
    let mut client = server.connect();
    pause();
    for part in [
        "POST /echo HTTP/1.1\r\nHo",
        "st: x\r\nContent-Length: 4\r\n\r\nab",
        "cd",
    ] {
        client.get_mut().write_all(part.as_bytes()).unwrap();
        pause();
    }
    assert_eq!(response(&mut client, false).body, b"abcd");
    // The server waits for this request while it drains.
    let head = "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\nef";
    client.get_mut().write_all(head.as_bytes()).unwrap();
    pause();
    assert_eq!(server.ask("/stop").body, b"stopping");
    pause();
    client.get_mut().write_all(b"gh").unwrap();
    assert_eq!(response(&mut client, false).body, b"efgh");
    closed(&mut client);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 3, "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
}

#[test]
fn actor_http_longest_write_and_response_timeouts_never_expire() {
    let server = Server::start(
        EVENTS,
        &[("unlimited", "True"), ("observe_blocked", "True")],
    );
    let mut blocked = server.connect();
    blocked
        .get_mut()
        .write_all(b"GET /blocked HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    // The handler produces more than the socket takes, so output stalls.
    server.wait_for_state(1);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(response(&mut blocked, false).body.len(), 16777216);
    drop(blocked);
    let summary = server.finish();
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
}

#[test]
fn actor_http_longest_handshake_timeout_never_expires() {
    let server = Server::start(SIMPLE, &[("unlimited", "True"), ("secure", "True")]);
    exercise_tls_requests(&server);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 4, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 8, "{summary}");
}

/// A pipe nobody reads fills up. A trap must then neither stop the other
/// connections nor end the server, and reports resume once the pipe is read.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_http_traps_do_not_wait_for_a_full_standard_error() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    const O_NONBLOCK: i32 = 0o4000;

    let (mut reader, writer) = std::io::pipe().unwrap();
    // A second description of the pipe, so the server's stays blocking.
    let mut filler = std::fs::File::options()
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", writer.as_raw_fd()))
        .unwrap();
    let mut filled = 0;
    while let Ok(count) = filler.write(&[b'x'; 4096]) {
        filled += count;
    }
    drop(filler);
    let server = Server::start_command(&format!("{COMMON}\n{SIMPLE}"), |executable, _| {
        let mut command = Command::new(executable);
        command.stderr(writer);
        command
    });
    for path in ["/trap", "/oom", "/trap"] {
        assert!(server.try_ask(path).is_none());
        assert_eq!(server.ask("/").body, b"home");
    }
    reader.read_exact(&mut vec![0; filled]).unwrap();
    for path in ["/trap", "/oom"] {
        assert!(server.try_ask(path).is_none());
    }
    let summary = server.finish();
    assert_eq!(counter(&summary, "trapped"), 5, "{summary}");
    let mut reports = String::new();
    reader.read_to_string(&mut reports).unwrap();
    let lines: Vec<_> = reports.lines().collect();
    let contained = "note: contained in an actor; its heap is discarded";
    assert_eq!(lines.len(), 5, "{reports}");
    assert_eq!(
        lines[0],
        "note: 3 earlier trap reports are missing or cut short; standard error was full"
    );
    assert!(
        lines[1].starts_with("error: ") && lines[1].ends_with(": unwrap on Nothing"),
        "{reports}"
    );
    assert_eq!(lines[2], contained);
    assert!(lines[3].starts_with("error: "), "{reports}");
    assert_eq!(lines[4], contained);
}

#[test]
fn actor_http_many_keepalive_requests_reuse_bounded_connection_state() {
    let server = Server::start(SIMPLE, &[]);
    let mut clients: Vec<_> = (0..8).map(|_| server.connect()).collect();
    for round in 0..20 {
        let size = [0, 1, 255, 1024, 3000][round % 5];
        let body = vec![b'a' + u8::try_from(round % 26).unwrap(); size];
        for client in &mut clients {
            write!(
                client.get_mut(),
                "POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: {size}\r\n\r\n"
            )
            .unwrap();
            client.get_mut().write_all(&body).unwrap();
        }
        for client in &mut clients {
            assert_eq!(response(client, false).body, body);
        }
    }
    drop(clients);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 160);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_streaming_retries_short_writes_and_finishes_during_drain() {
    let server = Server::start(EVENTS, &[]);
    assert_eq!(server.ask("/large").body, vec![b'x'; 262144]);
    let mut delayed = server.connect();
    delayed
        .get_mut()
        .write_all(b"GET /delay HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    // Read the response head and first chunk before triggering shutdown.
    let mut line = String::new();
    loop {
        line.clear();
        delayed.read_line(&mut line).unwrap();
        if line == "\r\n" {
            break;
        }
    }
    line.clear();
    delayed.read_line(&mut line).unwrap();
    assert_eq!(line, "5\r\n");
    let mut first = [0; 7];
    delayed.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"first\r\n");
    assert_eq!(server.ask("/stop").status, 200);
    let mut tail = Vec::new();
    delayed.read_to_end(&mut tail).unwrap();
    assert_eq!(tail, b"4\r\nlast\r\n0\r\n\r\n");
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 3);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_tls_handshake_timeouts_and_close_notify() {
    let server = Server::start(SIMPLE, &[("secure", "True"), ("timeout_ms", "500u32")]);
    exercise_tls_connections(&server);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 4);
    assert_eq!(counter(&summary, "trapped"), 8);
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_https_parallel_contains_traps_and_drains() {
    let source = include_str!("fixtures/actor_http/parallel_tls.plenty")
        .replace("FIXTURES", &support::tls_fixtures());
    let server = Server::start_program(&source);
    exercise_tls_connections(&server);
    // Two live sessions fill the stage-wide limit. Refusing a third handshake
    // must leave both admitted connections usable.
    let probe = r#"import http.client, ssl, sys
ctx = ssl.create_default_context(cafile=sys.argv[2])
def connect():
    return http.client.HTTPSConnection("localhost", int(sys.argv[1]), timeout=5, context=ctx)
def check(peer):
    peer.request("GET", "/")
    response = peer.getresponse()
    assert response.status == 200 and response.read() == b"home"
a, b, excess = connect(), connect(), connect()
try:
    check(a)
    check(b)
    try:
        excess.connect()
    except (ssl.SSLEOFError, ConnectionResetError):
        pass
    else:
        raise AssertionError("excess handshake succeeded")
    check(a)
    check(b)
    b.close()
    a.request("GET", "/stop", headers={"Connection": "close"})
    response = a.getresponse()
    assert response.status == 200 and response.read() == b"stopping"
finally:
    for peer in (a, b, excess):
        peer.close()
"#;
    let output = Command::new("python3")
        .args([
            "-c",
            probe,
            &server.port.to_string(),
            &format!("{}/ca.pem", support::tls_fixtures()),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 9);
    assert_eq!(counter(&summary, "rejected"), 1);
    assert!(
        summary.lines().any(|line| line == "drained True"),
        "{summary}"
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_parallel_event_servers_stream_allocating_mail() {
    let source = include_str!("fixtures/actor_http/parallel_events.plenty")
        .replace("FIXTURES", &support::tls_fixtures());
    for secure in ["False", "True"] {
        let server = Server::start_program(&source.replace("WITH_TLS", secure));
        let client = r#"import http.client, ssl, sys
port = int(sys.argv[1])
ctx = ssl.create_default_context(cafile=sys.argv[2])
def connect():
    if sys.argv[3] == 'True':
        return http.client.HTTPSConnection('localhost', port, context=ctx, timeout=8)
    return http.client.HTTPConnection('localhost', port, timeout=8)
a, b = connect(), connect()
try:
    large = bytes(range(256)) * 240
    a.request('POST', '/echo', body=large)
    first = a.getresponse()
    assert first.status == 200 and first.chunked
    b.request('POST', '/echo', body=b'another connection')
    assert b.getresponse().read() == b'another connection'
    assert first.read() == large
    a.request('POST', '/echo', body=b'keep-alive')
    assert a.getresponse().read() == b'keep-alive'
    b.close()
    a.request('GET', '/stop', headers={'Connection': 'close'})
    assert a.getresponse().read() == b'stopping'
finally:
    a.close()
    b.close()
"#;
        let output = Command::new("python3")
            .args([
                "-c",
                client,
                &server.port.to_string(),
                &format!("{}/ca.pem", support::tls_fixtures()),
                secure,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "TLS={secure}: {}\n{}",
            String::from_utf8_lossy(&output.stderr),
            server.errors()
        );
        let summary = server.finish();
        assert_eq!(counter(&summary, "requests"), 4, "{summary}");
        assert_eq!(counter(&summary, "rejected"), 0, "{summary}");
        assert_eq!(counter(&summary, "errors"), 0, "{summary}");
        assert!(
            summary.lines().any(|line| line == "drained True"),
            "{summary}"
        );
    }
}

fn exercise_tls_connections(server: &Server) {
    let mut silent = server.connect();
    closed(&mut silent);
    exercise_tls_requests(server);
}

/// A plaintext probe, then twelve requests, of which eight trap.
fn exercise_tls_requests(server: &Server) {
    let mut plaintext = server.connect();
    plaintext
        .get_mut()
        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    // A TLS alert may precede closure after receiving plaintext.
    let mut discarded = Vec::new();
    match plaintext.read_to_end(&mut discarded) {
        Ok(_) => (),
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => (),
        other => panic!("plaintext TLS probe did not terminate: {other:?}"),
    }
    #[cfg(target_os = "linux")]
    let before = server.fds();
    let source = include_str!("fixtures/actor_http/tls_client.plenty")
        .replace("PORT", &server.port.to_string())
        .replace("FIXTURES", &support::tls_fixtures());
    let (dir, executable) = support::build_file(&source);
    let output_path = dir.path().join("client-output");
    let output_file = std::fs::File::create(&output_path).unwrap();
    let mut client = Command::new(executable)
        .stdout(output_file.try_clone().unwrap())
        .stderr(output_file)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + WAIT;
    let status = loop {
        if let Some(status) = client.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = client.kill();
            let _ = client.wait();
            panic!(
                "TLS client timed out: {}",
                std::fs::read_to_string(&output_path).unwrap()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let output = std::fs::read_to_string(output_path).unwrap();
    assert!(status.success(), "{status}: {output}");
    assert_eq!(output, "True\n".repeat(12));
    #[cfg(target_os = "linux")]
    {
        let deadline = Instant::now() + Duration::from_secs(2);
        while server.fds() > before && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            server.fds() <= before,
            "TLS descriptors leaked across traps"
        );
    }
}

#[test]
fn actor_http_stalled_reader_expires_while_other_clients_progress() {
    let server = Server::start(
        EVENTS,
        &[
            ("timeout_ms", "200u32"),
            ("response_timeout_ms", "0u32"),
            ("observe_blocked", "True"),
        ],
    );
    let mut blocked = server.connect();
    blocked
        .get_mut()
        .write_all(b"GET /blocked HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let started_queries = server.wait_for_state(1);
    assert_eq!(server.ask("/health").body, b"healthy");
    // Keep all response bytes unread until this connection actor is dropped.
    // A fixed sleep races server scheduling: starting to read too soon frees
    // its socket window and lets the entire response complete (issue #651).
    // Disable the overall response timeout so only the write-stall deadline
    // can retire the still-producing handler. WAIT only bounds this test.
    let stopped_queries = server.wait_for_state(2);
    let mut partial = Vec::new();
    match blocked.read_to_end(&mut partial) {
        Ok(_) => (),
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => (),
        other => panic!("stalled response did not terminate: {other:?}"),
    }
    assert!(partial.starts_with(b"HTTP/1.1 200"));
    assert!(
        partial.len() < 16777216,
        "write deadline did not cut stalled response"
    );
    drop(blocked);
    let summary = server.finish();
    assert_eq!(
        counter(&summary, "requests"),
        1 + started_queries + stopped_queries,
        "{summary}"
    );
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
}

#[test]
fn actor_http_handlers_can_drive_nonblocking_outbound_connections() {
    let upstream = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = upstream.local_addr().unwrap().port();
    upstream.set_nonblocking(true).unwrap();
    let upstream_task = std::thread::spawn(move || {
        let deadline = Instant::now() + WAIT;
        let mut received = 0;
        while received < 2 {
            match upstream.accept() {
                Ok((mut stream, _)) => {
                    stream.set_read_timeout(Some(WAIT)).unwrap();
                    stream.set_write_timeout(Some(WAIT)).unwrap();
                    let mut ping = [0; 4];
                    stream.read_exact(&mut ping).unwrap();
                    assert_eq!(&ping, b"ping");
                    std::thread::sleep(Duration::from_millis(25));
                    stream.write_all(b"upstream").unwrap();
                    received += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "outbound dial did not arrive");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("upstream accept: {error}"),
            }
        }
    });
    let handler = include_str!("fixtures/actor_http/outbound.plenty");
    let server = Server::start(handler, &[("upstream_port", &format!("{port}u16"))]);
    // Both admission and readiness continue while the first upstream delays.
    let mut first = server.connect();
    let mut second = server.connect();
    for client in [&mut first, &mut second] {
        client
            .get_mut()
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
    }
    assert_eq!(response(&mut first, false).body, b"upstream");
    assert_eq!(response(&mut second, false).body, b"upstream");
    upstream_task.join().unwrap();
    drop((first, second));
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 2);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_direct_body_survives_short_writes_head_and_reuse() {
    let server = Server::start(SIMPLE, &[]);
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(
            concat!(
                "HEAD /direct HTTP/1.1\r\nHost: x\r\n\r\n",
                "GET /retry-direct HTTP/1.1\r\nHost: x\r\n\r\n",
                "GET /direct HTTP/1.1\r\nHost: x\r\n\r\n",
                "GET / HTTP/1.1\r\nHost: x\r\n\r\n",
            )
            .as_bytes(),
        )
        .unwrap();
    let head = response(&mut client, true);
    assert_eq!(head.header("content-length"), Some("3000"));
    assert_eq!(response(&mut client, false).body, b"retried");
    let mut expected = vec![0; 3000];
    expected[0] = b'A';
    expected[2999] = b'Z';
    assert_eq!(response(&mut client, false).body, expected);
    assert_eq!(response(&mut client, false).body, b"home");
    drop(client);
    assert_eq!(counter(&server.finish(), "trapped"), 0);
}

#[test]
fn actor_http_whole_response_limits_are_atomic_and_bodyless_statuses_have_no_length() {
    let server = Server::start(SIMPLE, &[]);
    for (path, status) in [("/empty204", 204), ("/empty304", 304)] {
        let reply = server.ask(path);
        assert_eq!(reply.status, status);
        assert_eq!(reply.header("content-length"), None);
        assert_eq!(reply.header("transfer-encoding"), None);
    }
    assert_eq!(server.ask("/invalid204").status, 500);
    let mut explicit = server.connect();
    explicit
        .get_mut()
        .write_all(b"GET /explicit-close HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert_eq!(response(&mut explicit, false).body, b"bye");
    closed(&mut explicit);
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(b"POST /echo HTTP/1.1\r\nHost: x\r\nContent-Length: 4000\r\n\r\n")
        .unwrap();
    client.get_mut().write_all(&vec![b'x'; 4000]).unwrap();
    // Body alone fits pending_output; encoded head plus body does not.
    // Failure must still permit a complete500, without a partial200 prefix.
    assert_eq!(response(&mut client, false).status, 500);
    closed(&mut client);
    assert_eq!(server.ask("/").status, 200);
    assert_eq!(counter(&server.finish(), "trapped"), 0);
}

#[test]
fn actor_http_custom_head_limits_http10_expect_and_blank_eof() {
    let server = Server::start(SIMPLE, &[("max_line", "16384"), ("max_head", "65536")]);
    let mut client = server.connect();
    write!(
        client.get_mut(),
        "GET / HTTP/1.1\r\nHost: x\r\nX-Large: {}\r\nConnection: close\r\n\r\n",
        "v".repeat(9000)
    )
    .unwrap();
    assert_eq!(response(&mut client, false).body, b"home");
    closed(&mut client);
    let mut old = server.connect();
    old.get_mut()
        .write_all(b"POST /echo HTTP/1.0\r\nContent-Length: 2\r\nExpect: 100-continue\r\n\r\nhi")
        .unwrap();
    let reply = response(&mut old, false);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, b"hi");
    closed(&mut old);
    let mut blank = server.connect();
    blank.get_mut().write_all(b"\r\n\r\n").unwrap();
    blank.get_mut().shutdown(Shutdown::Write).unwrap();
    closed(&mut blank);
    assert_eq!(counter(&server.finish(), "trapped"), 0);
}

#[test]
fn actor_http_force_drain_reclaims_actor_with_perpetually_full_mailbox() {
    // Only the 2 s drain deadline can end the busy response: its response
    // timeout is longer than `finish`'s own wait.
    let server = Server::start(EVENTS, &[("response_timeout_ms", "60000u32")]);
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(b"GET /busy HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut line = String::new();
    loop {
        line.clear();
        client.read_line(&mut line).unwrap();
        if line == "\r\n" {
            break;
        }
    }
    let start = Instant::now();
    let summary = server.finish();
    assert!(start.elapsed() >= Duration::from_secs(1));
    assert_eq!(counter(&summary, "trapped"), 0);
    assert_eq!(counter(&summary, "requests"), 0);
}

#[test]
fn actor_http_sigterm_finishes_an_inflight_response_before_exit() {
    let server = Server::start(EVENTS, &[("signal_stop", "True")]);
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(b"GET /delay HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut line = String::new();
    loop {
        line.clear();
        client.read_line(&mut line).unwrap();
        if line == "\r\n" {
            break;
        }
    }
    line.clear();
    client.read_line(&mut line).unwrap();
    assert_eq!(line, "5\r\n");
    let mut first = [0; 7];
    client.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"first\r\n");
    assert!(
        Command::new("kill")
            .args(["-TERM", &server.child.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let mut tail = Vec::new();
    client.read_to_end(&mut tail).unwrap();
    assert_eq!(tail, b"4\r\nlast\r\n0\r\n\r\n");
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 1);
    assert_eq!(counter(&summary, "trapped"), 0);
}

fn request_https_shutdown(server: &Server) {
    let code = r#"import socket, ssl, sys
context = ssl.create_default_context(cafile=sys.argv[2])
stream = context.wrap_socket(socket.create_connection(('127.0.0.1', int(sys.argv[1])), timeout=5), server_hostname='localhost')
stream.sendall(b'GET /stop HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n')
received = b''
while b'\r\n\r\n' not in received:
    received += stream.recv(1)
assert received.startswith(b'HTTP/1.1 200')
body = b''
while len(body) < 8:
    piece = stream.recv(8 - len(body))
    assert piece
    body += piece
assert body == b'stopping'
# Deliberately omit unwrap(): close the TCP stream without TLS close_notify.
stream.close()
"#;
    let output = Command::new("python3")
        .args([
            "-c",
            code,
            &server.port.to_string(),
            &format!("{}/ca.pem", support::tls_fixtures()),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn actor_https_shutdown_request_survives_peer_omitting_close_notify() {
    let server = Server::start(SIMPLE, &[("secure", "True")]);
    request_https_shutdown(&server);
    // A report proves serve returned before stdin cancellation. The fixture
    // deliberately joins its stdin reader only after printing these lines.
    assert_eq!(
        server
            .lines
            .recv_timeout(Duration::from_secs(4))
            .expect("TLS peer close lost shutdown request"),
        "requests 1"
    );
    let summary = server.finish();
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_connection_churn_reclaims_admission_slots_while_mail_keeps_arriving() {
    let server = Server::start(SIMPLE, &[("capacity", "64")]);
    let port = server.port;
    std::thread::scope(|scope| {
        let mut clients = Vec::new();
        for _ in 0..16 {
            clients.push(scope.spawn(move || {
                for _ in 0..320 {
                    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    stream.set_read_timeout(Some(WAIT)).unwrap();
                    stream.set_write_timeout(Some(WAIT)).unwrap();
                    let mut client = BufReader::new(stream);
                    client
                        .get_mut()
                        .write_all(b"GET / HTTP/1.0\r\n\r\n")
                        .unwrap();
                    assert_eq!(response(&mut client, false).body, b"home");
                    closed(&mut client);
                }
            }));
        }
        for client in clients {
            client.join().unwrap();
        }
    });
    assert_eq!(server.ask("/").body, b"home");
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 5121);
    assert_eq!(counter(&summary, "rejected"), 0);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_https_many_new_connections_preserve_admission_and_shutdown_control() {
    let server = Server::start(
        SIMPLE,
        &[
            ("secure", "True"),
            ("capacity", "256"),
            ("timeout_ms", "5000u32"),
        ],
    );
    // Separate processes bound the whole workload as well as each socket wait.
    // The client uses fresh connections and 16 workers, including on release
    // images whose system curl predates parallel mode (issue #670).
    let output = Command::new("python3")
        .args([
            "-c",
            "import subprocess,sys; raise SystemExit(subprocess.run(sys.argv[1:], timeout=40).returncode)",
            "python3", "-c", include_str!("fixtures/actor/http_churn.py"),
            &server.port.to_string(),
            &format!("{}/ca.pem", support::tls_fixtures()),
        ])
        .output().unwrap();
    let statuses = String::from_utf8(output.stdout).unwrap();
    let failures: Vec<_> = statuses
        .lines()
        .filter(|line| !line.starts_with("200 "))
        .take(16)
        .collect();
    if !output.status.success() || statuses.lines().count() != 5000 || !failures.is_empty() {
        // Cancel through stdin and collect accounting even when the client fails;
        // dropping the process at the assertion would lose this evidence.
        let errors = server.errors();
        let summary = server.finish();
        panic!(
            "HTTPS churn: client {}; {} transfers; failures: {failures:?}\n{}\nserver:\n{summary}\n{errors}",
            output.status,
            statuses.lines().count(),
            String::from_utf8_lossy(&output.stderr),
        );
    }
    request_https_shutdown(&server);
    assert_eq!(
        server
            .lines
            .recv_timeout(Duration::from_secs(4))
            .expect("shutdown stalled after HTTPS churn"),
        "requests 5001"
    );
    let summary = server.finish();
    assert_eq!(counter(&summary, "rejected"), 0);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_mixed_traps_and_stalled_heads_preserve_healthy_admission() {
    let server = Server::start(SIMPLE, &[("capacity", "64"), ("timeout_ms", "30000u32")]);
    let mut stalled: Vec<_> = (0..32).map(|_| server.connect()).collect();
    for client in &mut stalled {
        client
            .get_mut()
            .write_all(b"GET / HTTP/1.1\r\nHost:")
            .unwrap();
    }
    let port = server.port;
    std::thread::scope(|scope| {
        let mut clients = Vec::new();
        for _ in 0..8 {
            clients.push(scope.spawn(move || {
                for turn in 0..64 {
                    if turn % 8 == 0 {
                        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                        stream.set_read_timeout(Some(WAIT)).unwrap();
                        stream.set_write_timeout(Some(WAIT)).unwrap();
                        let mut trapped = BufReader::new(stream);
                        trapped
                            .get_mut()
                            .write_all(b"GET /trap HTTP/1.1\r\nHost: x\r\n\r\n")
                            .unwrap();
                        closed(&mut trapped);
                    }
                    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    stream.set_read_timeout(Some(WAIT)).unwrap();
                    stream.set_write_timeout(Some(WAIT)).unwrap();
                    let mut client = BufReader::new(stream);
                    client
                        .get_mut()
                        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                        .unwrap();
                    assert_eq!(response(&mut client, false).body, b"home");
                    closed(&mut client);
                }
            }));
        }
        for client in clients {
            client.join().unwrap();
        }
    });
    // Keep incomplete heads alive through cancellation; the force deadline
    // must reclaim them while completed healthy responses remain counted.
    let summary = server.finish();
    drop(stalled);
    assert_eq!(counter(&summary, "requests"), 512);
    assert_eq!(counter(&summary, "rejected"), 0);
    assert_eq!(counter(&summary, "trapped"), 64);
}

#[test]
fn actor_http_concurrent_responses_preserve_application_messages_and_timers() {
    let server = Server::start(
        include_str!("fixtures/actor_http/notices.plenty"),
        &[("capacity", "128"), ("timeout_ms", "5000u32")],
    );
    let mut clients: Vec<_> = (0..64).map(|_| server.connect()).collect();
    for client in &mut clients {
        client
            .get_mut()
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
    }
    for client in &mut clients {
        assert_eq!(response(client, false).body, b"scheduled");
    }
    // No wait is needed before /count. Each self-message was queued before
    // the next request's Ready, and the stage alternates due notices with
    // mailbox mail, so the 0 s timer is delivered before that Ready too. See
    // `deliver` in stdlib/std/actor.plenty and book/src/design/stdlib/actor.md.
    for client in &mut clients {
        client
            .get_mut()
            .write_all(b"GET /count HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
    }
    for client in &mut clients {
        assert_eq!(response(client, false).body, b"2");
    }
    drop(clients);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 128);
    assert_eq!(counter(&summary, "trapped"), 0);
}

#[test]
fn actor_http_concurrent_pipelines_count_each_response_once() {
    const CLIENTS: i64 = 64;
    const PIPELINED: i64 = 8;
    let server = Server::start(SIMPLE, &[("capacity", "128"), ("timeout_ms", "5000u32")]);
    let mut clients: Vec<_> = (0..CLIENTS).map(|_| server.connect()).collect();
    // Confirm admission before submitting the simultaneous pipelined burst.
    for client in &mut clients {
        client
            .get_mut()
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        assert_eq!(response(client, false).body, b"home");
    }
    let pipeline =
        b"GET /count HTTP/1.1\r\nHost: x\r\n\r\n".repeat(usize::try_from(PIPELINED).unwrap());
    for client in &mut clients {
        client.get_mut().write_all(&pipeline).unwrap();
    }
    for client in &mut clients {
        for request in 2..=PIPELINED + 1 {
            assert_eq!(response(client, false).body, request.to_string().as_bytes());
        }
    }
    drop(clients);
    let summary = server.finish();
    let requests = CLIENTS * (PIPELINED + 1);
    assert_eq!(counter(&summary, "requests"), requests, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    assert_eq!(counter(&summary, "lost"), 0, "{summary}");
    // Repeated self-continuations used to make dozens of attempts per response.
    assert!(counter(&summary, "full") < requests * 32, "{summary}");
    assert!(counter(&summary, "delivered") < requests * 32, "{summary}");
}

#[test]
fn actor_http_peer_eof_during_completion_closes_without_waiting_for_idle_timeout() {
    let server = Server::start(SIMPLE, &[("timeout_ms", "5000u32")]);
    let mut client = server.connect();
    // Deliver EOF with a second request already buffered and no further writes.
    client
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client
        .get_mut()
        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\nGET /count HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    client.get_mut().shutdown(Shutdown::Write).unwrap();
    assert_eq!(response(&mut client, false).body, b"home");
    assert_eq!(response(&mut client, false).body, b"2");
    closed(&mut client);
    drop(client);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 2, "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
}

#[test]
fn actor_http_counts_flushed_responses_with_exhausted_timers() {
    let server = Server::start(
        include_str!("fixtures/actor_http/control_pressure.plenty"),
        &[("capacity", "128"), ("timeout_ms", "5000u32")],
    );
    let mut clients: Vec<_> = (0..64).map(|_| server.connect()).collect();
    // Establish the connections before the application fills the shared pool.
    for client in &mut clients {
        client
            .get_mut()
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        assert_eq!(response(client, false).body, b"ready");
    }

    // One idle connection holds the spare timers. A second allocator could
    // take another connection's slot between cancelling and rearming its
    // phase deadline, independently of response completion accounting.
    let mut holder = clients.pop().unwrap();
    holder
        .get_mut()
        .write_all(b"GET /exhaust HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert_eq!(response(&mut holder, false).body, b"exhausted");
    for client in &mut clients {
        client
            .get_mut()
            .write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
    }
    for client in &mut clients {
        assert_eq!(response(client, false).body, b"ready");
        closed(client);
    }
    drop(clients);
    drop(holder);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 128, "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
    assert_eq!(counter(&summary, "lost"), 0, "{summary}");
}

#[test]
fn actor_http_completed_responses_survive_handler_errors() {
    let server = Server::start(
        include_str!("fixtures/actor_http/control_pressure.plenty"),
        &[("capacity", "128"), ("timeout_ms", "5000u32")],
    );
    let mut clients: Vec<_> = (0..64).map(|_| server.connect()).collect();
    for client in &mut clients {
        client
            .get_mut()
            .write_all(b"GET /fail HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
    }
    for client in &mut clients {
        assert_eq!(response(client, false).body, b"sent");
        closed(client);
    }
    drop(clients);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 64, "{summary}");
    assert_eq!(counter(&summary, "failed"), 64, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
    assert_eq!(counter(&summary, "lost"), 0, "{summary}");
}

#[test]
fn actor_http_idle_application_message_cannot_publish_another_response() {
    let server = Server::start(
        include_str!("fixtures/actor_http/control_pressure.plenty"),
        &[("timeout_ms", "5000u32")],
    );
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(b"GET /late HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    assert_eq!(response(&mut client, false).body, b"sent");
    closed(&mut client);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 1, "{summary}");
    assert_eq!(counter(&summary, "failed"), 1, "{summary}");
}

/// Standalone probes splice their own declarations into the HTTP module source.
/// Only the embedded module can call private operations. The serial branch of the
/// pinned retry returns false before touching any actor state. No probe asks
/// whether its client left, so the copy has no peer watch.
pub(super) fn serial_probe_source() -> String {
    let mut source = include_str!("../stdlib/std/actor/http/server.plenty").to_owned();
    for (private_call, replacement) in [
        ("std.actor.http_retry(context, resume)", "False"),
        ("        drop(__ready_peer(socket.descriptor()))\n", ""),
        ("            drop(__ready_peer_forget())\n", ""),
        ("match __ready_peer_token():", "match CancellationToken():"),
        (
            "ServerError.Net(from_io_error(error))",
            "ServerError.Allocation(error)",
        ),
    ] {
        assert_eq!(source.matches(private_call).count(), 1, "{private_call}");
        source = source.replacen(private_call, replacement, 1);
    }
    source
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_http_retired_credit_notices_leave_published_request_count_unchanged() {
    let source = format!(
        "{}\n{}\ndef main() -> ():\n    parked_counters()\n",
        serial_probe_source(),
        include_str!("fixtures/actor_http/parked_counters.plenty"),
    );
    let (_dir, executable) = support::build_file(&source);
    let output = support::output_within(&mut Command::new(executable), b"", WAIT);
    assert_eq!(
        String::from_utf8(support::assert_success(output).stdout).unwrap(),
        "parked True\npublished 0 18446744073709551615\nforeign increment False\nunchanged 0\nforeign True\nheaps 0\nheap_bytes 0\n"
    );
}

fn arithmetic_probe(source: &str, optimize: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&input, source).unwrap();
    let options = plenty::CompileOptions {
        optimize,
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&input, &executable, None, &options)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = support::output_within(&mut Command::new(executable), b"", WAIT);
    let output = support::assert_success(output);
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn actor_http_server_arithmetic_representation_boundaries() {
    let source = format!(
        "{}\n{}",
        serial_probe_source(),
        include_str!("fixtures/actor_http/arithmetic.plenty"),
    );
    for optimize in [false, true] {
        assert_eq!(
            arithmetic_probe(&source, optimize),
            "16777215 16777216 16777216 16777216 16777216\n0 448 9223372036854775743 0"
        );
    }
}

#[test]
fn actor_http_lingering_preserves_consumption_and_close_order() {
    let server = include_str!("../stdlib/std/actor/http/server.plenty");
    let helper = server
        .split("def lingering_after(")
        .nth(1)
        .unwrap()
        .split("def response(")
        .next()
        .unwrap();
    // Extract the production phase branch, keeping consumption/error/close
    // ordering intact. Only transport and lifecycle callbacks are modelled.
    let branch = server
        .split("        if self.phase == 5:\n")
        .nth(1)
        .unwrap()
        .split("        if self.phase >= 6:")
        .next()
        .unwrap();
    let branch = branch
        .lines()
        .map(|line| line.strip_prefix("    ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let source = format!(
        r#"
def lingering_after({helper}
@copy
enum ConsumeError:
    Consume

class WireProbe:
    count: i64
    output: i64
    reads: bool
    fail: bool
    consumed: i64
    closed: bool
    def available(self) -> i64:
        self.count
    def reading(self) -> bool:
        self.reads
    def pending(self) -> i64:
        self.output
    def consume(self: &mut WireProbe, count: i64, context: i64) -> Result[(), ConsumeError]:
        if self.fail:
            return Err(ConsumeError.Consume)
        self.consumed = count
        self.count = 0
        Ok(())
    def close(self: &mut WireProbe, context: i64) -> Result[(), ConsumeError]:
        self.closed = True
        Ok(())

class ClientProbe:
    lingering: i64
    stopped: bool
    resumed: bool
    def stop(self: &mut ClientProbe, context: i64) -> Result[(), ConsumeError]:
        self.stopped = True
        Ok(())
    def resume(self: &mut ClientProbe, context: i64) -> Result[(), ConsumeError]:
        self.resumed = True
        Ok(())
    def advance(self: &mut ClientProbe, wire: &mut WireProbe, context: i64) -> Result[(), ConsumeError]:
{branch}

def run(current: i64, count: i64, pending: i64, reading: bool, fail: bool) -> Result[(), IoError | AllocError]:
    mut client = ClientProbe(current, False, False)
    mut wire = WireProbe(count, pending, reading, fail, 0, False)
    print("__test_begin_no_allocations__")?
    result = client.advance(&mut wire, 0)
    print("__test_end_no_allocations__")?
    print(result.is_err(), client.lingering, wire.consumed, wire.closed, client.stopped, client.resumed)?
    Ok(())

def main() -> Result[(), IoError | AllocError]:
    run(16777215, 0, 0, True, False)?
    run(16777215, 1, 0, True, False)?
    run(16777215, i64.MAX, 1, True, False)?
    run(16777216, i64.MAX, 0, True, False)?
    run(0, 1, 0, False, False)?
    run(16777215, i64.MAX, 0, True, True)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        assert_eq!(
            arithmetic_probe(&source, optimize),
            concat!(
                "False 16777215 0 False False False\n",
                "False 16777216 1 True True False\n",
                "False 16777216 9223372036854775807 False False False\n",
                "False 16777216 9223372036854775807 True True False\n",
                "False 1 1 True True False\n",
                "True 16777216 0 False False False"
            )
        );
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_http_serves_other_connections_during_a_blocking_file_read() {
    use rustix::fs::{CWD, Mode, OFlags, mkfifoat, open};
    use rustix::io::Errno;

    for pinned in [false, true] {
        let fixture = tempfile::tempdir().unwrap();
        let fifo = fixture.path().join("input");
        mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR).unwrap();
        let handler = include_str!("fixtures/actor_http/blocking_file.plenty")
            .replace("FIFO_PATH", fifo.to_str().unwrap())
            .replace("USE_PINNED", if pinned { "True" } else { "False" });
        let server = Server::start_program(&handler);
        let mut waiting = server.connect();
        waiting
            .get_mut()
            .write_all(b"GET /file HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n")
            .unwrap();

        // A nonblocking writer can open only after the worker has reached the
        // reader's open. Until we send data and close, read_text cannot see EOF.
        let deadline = Instant::now() + WAIT;
        let mut upstream = loop {
            match open(
                &fifo,
                OFlags::WRONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(fd) => break std::fs::File::from(fd),
                Err(Errno::NXIO) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(error) => panic!("worker failed to open FIFO: {error}: {}", server.errors()),
            }
        };
        let health = server.ask("/health");
        assert_eq!(health.status, 200);
        assert_eq!(health.body, b"healthy");
        let excess = server.ask("/file");
        assert_eq!(excess.status, 503);
        assert_eq!(excess.body, b"busy");
        upstream.write_all(b"upstream released").unwrap();
        drop(upstream);
        let completed = response(&mut waiting, false);
        assert_eq!(completed.status, 200);
        assert_eq!(completed.body, b"upstream released");
        assert_eq!(server.ask("/stop").body, b"stopping");
        let summary = server.finish();
        assert_eq!(counter(&summary, "errors"), 0, "{summary}");
        if pinned {
            assert!(
                summary.lines().any(|line| line == "drained True"),
                "{summary}"
            );
        } else {
            assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
            assert_eq!(counter(&summary, "failed"), 0, "{summary}");
        }
    }
}

#[test]
fn actor_http_pool_workers_keep_their_distinct_effect_checks() {
    let source = include_str!("fixtures/actor_http/native_blocking.plenty")
        .replace("USE_NATIVE_POOL", "True");
    let forbidden = source.replace(
        "    mut child = command.spawn()?",
        "    drop(command.exec())\n    mut child = command.spawn()?",
    );
    let error = support::check_file_error(&forbidden);
    assert!(error.contains("std.process.Command.exec"), "{error}");

    let budgeted = source.replace(
        "    Ok(input)\n\npub class Handler",
        "    drop(std.process.command(\"/bin/true\").unwrap().spawn())\n    Ok(input)\n\npub class Handler",
    );
    let error = support::check_file_error(&budgeted);
    assert!(
        error.contains("blocking-job allocation contract"),
        "{error}"
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn actor_http_native_pool_runs_and_reaps_a_subprocess() {
    let source = include_str!("fixtures/actor_http/native_blocking.plenty");
    for native in ["True", "False"] {
        let server = Server::start_program(&source.replace("USE_NATIVE_POOL", native));
        let mismatch = server.ask("/mismatch");
        assert_eq!(mismatch.status, 409);
        assert_eq!(mismatch.body, b"original");
        // A refusal must leave the single job slot available.
        let run = server.ask("/run");
        assert_eq!(run.status, 200);
        assert_eq!(run.body, b"completed");
        assert_eq!(server.ask("/stop").body, b"stopping");
        assert_eq!(counter(&server.finish(), "errors"), 0);
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn actor_http_numeric_fetch_preserves_health_under_saturation_and_upstream_failure() {
    let upstream = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = upstream.local_addr().unwrap();
    upstream.set_nonblocking(true).unwrap();
    let source = include_str!("../examples/actor_http_fetch.plenty")
        .replace("127.0.0.1:18080", &address.to_string());
    let source = format!(
        "import std.actor\n{}\n{}",
        source.replace("def main() ->", "def serve() ->"),
        r#"def main() -> ():
    serve().unwrap()
    print("heaps", std.actor.heaps_live()).unwrap()
    print("heap_bytes", std.actor.heap_bytes_used()).unwrap()
"#
    );
    let server = Server::start_program(&source);
    let begin = |server: &Server| {
        let mut client = server.connect();
        client
            .get_mut()
            .write_all(b"GET /fetch HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n")
            .unwrap();
        client
    };
    let accept = || {
        let deadline = Instant::now() + WAIT;
        let conn = loop {
            match upstream.accept() {
                Ok((conn, _)) => break conn,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(error) => panic!("upstream accept: {error}"),
            }
        };
        conn.set_read_timeout(Some(WAIT)).unwrap();
        let mut reader = BufReader::new(conn);
        let mut head = String::new();
        loop {
            let start = head.len();
            assert_ne!(reader.read_line(&mut head).unwrap(), 0);
            if &head[start..] == "\r\n" {
                break;
            }
        }
        assert!(head.starts_with("GET /resource HTTP/1.1\r\n"), "{head}");
        reader.into_inner()
    };
    let mut pending = begin(&server);
    let mut peer = accept();
    assert_eq!(server.ask("/health").body, b"healthy");
    assert_eq!(server.ask("/fetch").status, 503);
    peer.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\ndata\r\n0\r\n\r\n")
        .unwrap();
    assert_eq!(response(&mut pending, false).body, b"data");
    let mut failed = begin(&server);
    accept()
        .write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n")
        .unwrap();
    assert_eq!(response(&mut failed, false).status, 502);
    let mut timed = begin(&server);
    let stalled = accept();
    assert_eq!(response(&mut timed, false).status, 504);
    drop(stalled);
    assert_eq!(server.ask("/stop").body, b"stopping");
    assert!(server.finish().lines().any(|line| line == "drained True"));

    // Exercise shutdown from a fresh pool so a timed-out job in its return
    // path cannot race admission of the job we expect to be cancelled.
    // Give that fetch a deadline longer than the socket read timeout. Only
    // cancellation can release it in time for the EOF assertion below.
    let server = Server::start_program(&source.replace("&seconds(2u32)", "&seconds(60u32)"));
    let mut pending = begin(&server);
    let mut stalled = accept();
    assert_eq!(server.ask("/stop").body, b"stopping");
    let stopped = response(&mut pending, false);
    assert_eq!(stopped.status, 503);
    assert_eq!(stopped.body, b"stopping");
    let mut end = [0u8; 1];
    assert_eq!(stalled.read(&mut end).unwrap(), 0);
    assert!(server.finish().lines().any(|line| line == "drained True"));
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn numeric_fetch_budget_refusals_leave_the_worker_available() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let program = include_str!("fixtures/actor_http/numeric_fetch_budget.plenty")
        .replace("ORIGIN", &listener.local_addr().unwrap().to_string());
    let (_dir, exe) = support::build_file(&program);
    listener.set_nonblocking(true).unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    let output = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::Acquire) {
                let mut peer = match listener.accept() {
                    Ok((socket, _)) => BufReader::new(socket),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(error) => panic!("budget origin accept: {error}"),
                };
                peer.get_ref().set_read_timeout(Some(WAIT)).unwrap();
                let mut line = String::new();
                // A worker can exhaust its budget before it writes the request.
                if peer.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let count = if line.starts_with("GET /large ") {
                    12000
                } else {
                    1
                };
                loop {
                    line.clear();
                    if peer.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let msg = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {count}\r\n\r\n{}",
                    "q".repeat(count)
                );
                // A refusal during parsing or body collection can close this socket.
                let _ = peer.get_mut().write_all(msg.as_bytes());
            }
        });
        let result = Command::new(exe).output();
        done.store(true, std::sync::atomic::Ordering::Release);
        result.unwrap()
    });
    assert!(output.status.success(), "{output:?}");
    let report = String::from_utf8(output.stdout).unwrap();
    let outcomes: Vec<_> = report
        .lines()
        .map(|line| {
            let values: Vec<_> = line
                .split_whitespace()
                .map(|s| s.parse::<u64>().unwrap())
                .collect();
            assert_eq!(values.len(), 3, "{report}");
            (values[1], values[2])
        })
        .collect();
    assert_eq!(outcomes.first(), Some(&(1, 1)), "{report}");
    assert_eq!(outcomes.last(), Some(&(2, 2)), "{report}");
    assert!(
        outcomes.contains(&(1, 2)),
        "no successful reuse after budget refusal: {report}"
    );
    assert!(
        outcomes
            .iter()
            .all(|(large, small)| (1..=2).contains(large) && (1..=2).contains(small)),
        "{report}"
    );
}

/// Answers each line with a digit for the connection and one for the line.
fn counting_backend() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let mut stream = BufReader::new(stream.unwrap());
            std::thread::spawn(move || {
                let mut line = String::new();
                let mut count = 0;
                while stream.read_line(&mut line).unwrap_or(0) > 0 {
                    count += 1;
                    line.clear();
                    let answer = format!("{}{count}", index + 1);
                    stream.get_mut().write_all(answer.as_bytes()).unwrap();
                }
            });
        }
    });
    port
}

/// The program of a fixture that calls `serve_with` or `serve_scoped_with`,
/// for the parallel server. A parallel report has no actor counts.
fn with_workers(source: &str, workers: usize) -> String {
    source
        .lines()
        .filter(|line| !line.contains("report.actors."))
        .map(|line| format!("{line}\n"))
        .collect::<String>()
        .replace("serve_scoped_with", "serve_scoped_with_parallel")
        .replace("serve_with", "serve_with_parallel")
        .replace("config, stop)", &format!("config, stop, {workers})"))
        .replace("server.Report:", "server.ParallelReport:")
}

/// Two HTTP connections in turn, the first with two requests, share one pooled
/// connection. Each has its own handler and copy of the settings.
fn check_values(scoped: &str, secure: &str, parallel: bool) {
    let backend = format!("{}u16", counting_backend());
    let mut source = Server::source(
        include_str!("fixtures/actor_http/valued.plenty"),
        &[
            ("scoped", scoped),
            ("secure", secure),
            ("backend", &backend),
        ],
    );
    if parallel {
        source = with_workers(&source, 2);
    }
    let server = Server::start_program(&source);
    let code = r#"import http.client, ssl, sys
def connect():
    if sys.argv[2] == 'True':
        context = ssl.create_default_context(cafile=sys.argv[3])
        return http.client.HTTPSConnection('localhost', int(sys.argv[1]), timeout=8, context=context)
    return http.client.HTTPConnection('127.0.0.1', int(sys.argv[1]), timeout=8)
def ask(client, path):
    client.request('GET', path)
    reply = client.getresponse()
    print(reply.status, reply.read().decode())
first, second = connect(), connect()
ask(first, '/')
ask(first, '/')
ask(second, '/')
ask(second, '/stop')
"#;
    let output = Command::new("python3")
        .args([
            "-c",
            code,
            &server.port.to_string(),
            secure,
            &format!("{}/ca.pem", support::tls_fixtures()),
        ])
        .output()
        .unwrap();
    let shown = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        shown,
        "200 hello! 1 11\n200 hello! 2 12\n200 hello! 1 13\n200 stopping\n",
        "scoped {scoped}, secure {secure}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 4);
    if !parallel {
        assert_eq!(counter(&summary, "trapped"), 0);
    }
}

#[test]
fn handlers_built_from_a_value_share_a_pool() {
    for scoped in ["False", "True"] {
        for secure in ["False", "True"] {
            check_values(scoped, secure, false);
        }
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn parallel_handlers_built_from_a_value_share_a_pool() {
    check_values("False", "True", true);
    check_values("True", "False", true);
}

/// Many connections at once use the text of one factory value. Some end with
/// a trap, an error or a client that leaves, while others still read theirs.
fn check_text(scoped: &str, workers: Option<usize>) {
    let mut source = Server::source(
        include_str!("fixtures/actor_http/text.plenty"),
        &[("scoped", scoped)],
    );
    if let Some(workers) = workers {
        source = with_workers(&source, workers);
    }
    let server = Server::start_program(&source);
    let token = "secret-".repeat(100);
    let ask = |client: &mut BufReader<TcpStream>, path: &str, token: &str| {
        write!(
            client.get_mut(),
            "GET {path} HTTP/1.1\r\nHost: x\r\nX-Token: {token}\r\n\r\n"
        )
        .unwrap();
    };
    std::thread::scope(|threads| {
        for thread in 0..8 {
            let (port, token) = (server.port, &token);
            threads.spawn(move || {
                for round in 0..12 {
                    let mut client = connect(port);
                    for call in 1..=4 {
                        ask(&mut client, "/", token);
                        let reply = response(&mut client, false);
                        assert_eq!(reply.status, 200);
                        assert_eq!(
                            String::from_utf8(reply.body).unwrap(),
                            format!(
                                "{call} {}{} eu service.internal:8080 service.internal:8080",
                                "a prefix ".repeat(20),
                                "+".repeat(call)
                            )
                        );
                    }
                    match (thread + round) % 4 {
                        0 => ask(&mut client, "/trap", token),
                        1 => ask(&mut client, "/fail", token),
                        // Leaves with a response under way.
                        2 => ask(&mut client, "/", token),
                        _ => {
                            ask(&mut client, "/", "secret-");
                            assert_eq!(response(&mut client, false).status, 401);
                        }
                    }
                    if (thread + round) % 4 < 2 {
                        let mut rest = vec![];
                        let _ = client.read_to_end(&mut rest);
                    }
                }
            });
        }
    });
    assert_eq!(server.ask("/stop").body, b"stopping");
    let errors = server.errors();
    let summary = server.finish();
    assert_eq!(errors.matches("unwrap on Nothing").count(), 24, "{errors}");
    if workers.is_none() {
        assert_eq!(counter(&summary, "trapped"), 24);
    }
}

#[test]
fn a_factory_and_its_handlers_hold_text() {
    check_text("False", None);
    check_text("True", None);
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn parallel_handlers_hold_the_text_of_one_factory() {
    check_text("False", Some(4));
    check_text("True", Some(4));
}

/// The message names the program's own field, not the server's.
#[test]
fn a_rejected_handler_field_is_named_with_what_to_store() {
    let source = r#"
import std.actor.http.server as server
import std.net
from std.sync import CancellationToken, Mutex

pub class Cache:
    hits: Shared[Mutex[i64]]

pub class App:
    cache: Option[Cache]

    pub def handle(self: &mut App, request: server.Request, response: &mut server.Response) -> Result[(), server.ServerError]:
        response.send_text(200, "ok")

pub class Settings:
    name: str

    pub def create(self) -> Result[App, AllocError]:
        Ok(App(Nothing))

    pub def duplicate(self) -> Result[Settings, AllocError]:
        Ok(Settings(self.name))

def main() -> ():
    listener = std.net.listen(&std.net.loopback_v4(0u16), 1).unwrap()
    stop = CancellationToken().unwrap()
    drop(server.SERVE)
"#;
    for (serve, message) in [
        (
            "serve_with(listener, Nothing, Settings(\"home\"), &server.config(), &stop)",
            "an actor node cannot hold ",
        ),
        (
            "serve_with_parallel(listener, Nothing, Settings(\"home\"), &server.config(), &stop, 2)",
            "a parallel actor node cannot hold ",
        ),
    ] {
        let error = support::check_file_error(&source.replace("SERVE", serve));
        for part in [
            message,
            "`Shared[std.sync.Mutex[i64]]` (field `hits` of `Cache`)",
            "store plain values, `str` or `Bytes`",
        ] {
            assert!(error.contains(part), "{error}");
        }
    }
}

#[test]
fn scoped_http_keeps_fields_until_body_completion_and_resets() {
    let server = Server::start(include_str!("fixtures/actor_http/scoped.plenty"), &[]);
    let mut client = server.connect();
    client.get_mut().write_all(
        b"POST /first HTTP/1.1\r\nHost: x\r\nX: one\r\nx: two\r\nContent-Length: 3\r\nExpect: 100-continue\r\n\r\n",
    ).unwrap();
    assert_eq!(response(&mut client, false).status, 100);
    client.get_mut().write_all(
        b"abcPOST /second HTTP/1.1\r\nHost: x\r\nX: three\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\nEnd: yes\r\n\r\nHEAD / HTTP/1.1\r\nHost: x\r\n\r\nPOST /empty HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /last HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    ).unwrap();
    assert_eq!(
        response(&mut client, false).body,
        b"1 POST /first abc X=one x=two"
    );
    assert_eq!(
        response(&mut client, false).body,
        b"2 POST /second x X=three End=yes"
    );
    let head = response(&mut client, true);
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some("9"));
    assert_eq!(
        response(&mut client, false).body,
        b"4 POST /empty empty trailers"
    );
    assert_eq!(response(&mut client, false).body, b"5 GET /last ");
    closed(&mut client);
    assert_eq!(server.ask("/stop").body, b"stopping");
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 6);
    assert_eq!(counter(&summary, "trapped"), 0);
}

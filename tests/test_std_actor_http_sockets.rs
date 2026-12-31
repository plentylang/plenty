//! WebSockets and event streams of `std.actor.http.server`, checked byte for
//! byte over real sockets. The handler records its events, and the server
//! prints the record when it stops.
mod support;

use super::test_std_actor_http_server::{Reply, Server, WAIT, closed, counter, response};
use super::test_std_http_websocket::{KEY, close_code, frame, masked, read_frame, upgrade};
use std::io::{BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};

const SOCKETS: &str = include_str!("fixtures/actor_http/sockets.plenty");
const WRITABLE: &str = include_str!("fixtures/actor_http/writable.plenty");
const HOLD: &str = include_str!("fixtures/actor_http/hold.plenty");
const HOLD_CLIENT: &str = include_str!("fixtures/actor_http/hold_client.py");
const DISCONNECT: &str = include_str!("fixtures/actor_http/disconnect.plenty");
const DISCONNECT_CLIENT: &str = include_str!("fixtures/actor_http/disconnect_client.py");
const DISCONNECT_EVENTS: &str = include_str!("fixtures/actor_http/disconnect_events.plenty");
const FACTORY_ERROR: &str = include_str!("fixtures/actor_http/factory_error.plenty");
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

type Client = BufReader<TcpStream>;

fn send(client: &mut Client, bytes: &[u8]) {
    client.get_mut().write_all(bytes).unwrap();
}

/// Sends a handshake with `after` in the same write, and reads the answer.
fn handshake(server: &Server, path: &str, extra: &str, after: &[u8]) -> (Client, Reply) {
    let mut client = server.connect();
    let request = [upgrade(path, KEY, extra).as_bytes(), after].concat();
    send(&mut client, &request);
    // A 101 has no body, as an answer to HEAD has none.
    let reply = response(&mut client, true);
    (client, reply)
}

fn open(server: &Server, path: &str, after: &[u8]) -> Client {
    let (client, reply) = handshake(server, path, "", after);
    assert_eq!(reply.status, 101);
    client
}

/// Reads an unmasked whole frame.
fn receive(client: &mut Client) -> (u8, Vec<u8>) {
    let (last, opcode, is_masked, payload) = read_frame(client);
    assert!(last && !is_masked);
    (opcode, payload)
}

fn close_payload(code: u16, reason: &str) -> Vec<u8> {
    [&code.to_be_bytes(), reason.as_bytes()].concat()
}

/// Reads the server's close frame and answers it.
fn answer_close(client: &mut Client) -> Vec<u8> {
    let (opcode, payload) = receive(client);
    assert_eq!(opcode, CLOSE);
    send(client, &masked(CLOSE, &payload));
    closed(client);
    payload
}

fn get(server: &Server, method: &str, path: &str) -> Client {
    let mut client = server.connect();
    send(
        &mut client,
        format!("{method} {path} HTTP/1.1\r\nHost: x\r\nLast-Event-ID: 41\r\n\r\n").as_bytes(),
    );
    client
}

/// The handler's record: what precedes the server's report.
fn record(summary: &str) -> Vec<&str> {
    summary
        .lines()
        .take_while(|line| !line.starts_with("requests "))
        .collect()
}

#[test]
fn websocket_messages_controls_and_the_closing_handshake() {
    let server = Server::start(SOCKETS, &[]);
    // Frames that arrive with the handshake are not lost.
    let first = [masked(TEXT, b"early"), masked(PING, b"p")].concat();
    let (mut client, reply) = handshake(
        &server,
        "/ws",
        "Sec-WebSocket-Protocol: a, chat\r\n",
        &first,
    );
    assert_eq!(reply.status, 101);
    assert_eq!(
        reply.header("sec-websocket-accept"),
        Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
    );
    assert_eq!(reply.header("sec-websocket-protocol"), Some("chat"));
    assert_eq!(receive(&mut client), (TEXT, b"early".to_vec()));
    assert_eq!(receive(&mut client), (PONG, b"p".to_vec()));

    // A ping between fragments is answered first, and a character may span
    // fragments. The bytes arrive one at a time.
    let text = "hé".as_bytes();
    let key = Some([1, 2, 3, 4]);
    let bytes = [
        frame(TEXT, &text[..2], false, key),
        masked(PING, b"mid"),
        frame(0, &text[2..], true, key),
    ]
    .concat();
    for byte in bytes {
        send(&mut client, &[byte]);
    }
    let mut answers = [receive(&mut client), receive(&mut client)];
    answers.sort();
    assert_eq!(answers, [(TEXT, text.to_vec()), (PONG, b"mid".to_vec())]);

    // Longer messages than max_frame leave in fragments.
    let bytes = [
        frame(BINARY, &[b'z'; 800], false, key),
        frame(0, &[b'z'; 700], true, key),
    ]
    .concat();
    send(&mut client, &bytes);
    assert_eq!(
        read_frame(&mut client),
        (false, BINARY, false, vec![b'z'; 1024])
    );
    assert_eq!(read_frame(&mut client), (true, 0, false, vec![b'z'; 476]));

    // Replies may follow the message, from a timer.
    send(&mut client, &masked(TEXT, b"later"));
    assert_eq!(receive(&mut client), (TEXT, b"later".to_vec()));
    send(&mut client, &masked(TEXT, b"ping"));
    assert_eq!(receive(&mut client), (PING, b"probe".to_vec()));
    send(&mut client, &masked(PONG, b"probe"));

    send(&mut client, &masked(CLOSE, &close_payload(3001, "why")));
    assert_eq!(close_code(&receive(&mut client).1), 3001);
    closed(&mut client);

    // The handler closes; what it sends afterwards is refused.
    let mut client = open(&server, "/ws", &masked(TEXT, b"close"));
    assert_eq!(answer_close(&mut client), close_payload(4001, "bye"));

    // A message sent while accepting follows the 101.
    let mut client = open(&server, "/hello", b"");
    assert_eq!(receive(&mut client), (TEXT, b"welcome".to_vec()));
    drop(client);

    let summary = server.finish();
    let record = record(&summary);
    assert_eq!(
        record[..5],
        [
            "upgraded True",
            "closed 3001 b\"why\" False",
            "upgraded True",
            "open False",
            "Result[(), std.actor.http.server.ServerError].Err(std.actor.http.server.ServerError.WebSocket(std.http.websocket.session.SessionError.Closed))",
        ],
        "{summary}"
    );
    assert_eq!(record[5], "closed 4001 b\"bye\" False", "{summary}");
    assert_eq!(counter(&summary, "requests"), 3, "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
}

#[test]
fn websocket_refusals_leave_plain_http_answers() {
    let server = Server::start(SOCKETS, &[]);
    let old = upgrade("/ws", KEY, "").replace("Version: 13", "Version: 12");
    let short = upgrade("/ws", "c2hvcnQ=", "");
    let body = upgrade("/ws", KEY, "Content-Length: 1\r\n") + "x";
    let plain = "GET /ws HTTP/1.1\r\nHost: x\r\n\r\n".to_owned();
    for (request, status) in [(old, 426), (short, 400), (body, 400), (plain, 426)] {
        let mut client = server.connect();
        send(&mut client, request.as_bytes());
        let reply = response(&mut client, false);
        assert_eq!(reply.status, status, "{request}");
        if status == 426 {
            assert_eq!(reply.header("sec-websocket-version"), Some("13"));
            // RFC 9110 section 7.8: Upgrade is also named by Connection.
            assert_eq!(reply.header("upgrade"), Some("websocket"));
            assert_eq!(reply.header("connection"), Some("Upgrade"));
        }
    }
    let summary = server.finish();
    assert!(!summary.contains("closed "), "{summary}");
    assert_eq!(counter(&summary, "requests"), 4, "{summary}");
}

/// Faults end with the RFC 6455 close code, which the handler sees, without
/// disturbing other connections.
#[test]
fn websocket_faults_and_lost_clients_end_with_one_close_event() {
    let server = Server::start(SOCKETS, &[]);
    let mut bystander = open(&server, "/ws", b"");
    let large = [
        frame(TEXT, &[b'x'; 1024], false, Some([0; 4])),
        frame(0, &[b'x'; 1024], false, Some([0; 4])),
        frame(0, b"x", true, Some([0; 4])),
    ]
    .concat();
    let cases: [(Vec<u8>, u16); 7] = [
        (frame(TEXT, b"x", true, None), 1002),
        (masked(0x41, b"x"), 1002),
        (masked(0, b"x"), 1002),
        (masked(CLOSE, b"x"), 1002),
        (masked(TEXT, b"\xff"), 1007),
        (masked(TEXT, &[b'x'; 1025]), 1009),
        (large, 1009),
    ];
    let mut expected = Vec::new();
    for (bytes, code) in cases {
        let mut client = open(&server, "/ws", &bytes);
        assert_eq!(close_code(&answer_close(&mut client)), code);
        expected.push(format!("closed {code} b\"\" False"));
    }
    // No code, then a client that vanishes.
    let mut client = open(&server, "/ws", &masked(CLOSE, b""));
    assert_eq!(receive(&mut client), (CLOSE, vec![]));
    closed(&mut client);
    expected.push("closed 1005 b\"\" False".into());
    let client = open(&server, "/ws", b"");
    client.get_ref().shutdown(Shutdown::Write).unwrap();
    closed(&mut BufReader::new(client.into_inner()));
    expected.push("closed 1006 b\"\" False".into());

    // A handler error closes with 1011 and is the handler's last event.
    for (path, bytes) in [("/ws", masked(TEXT, b"fail")), ("/refail", vec![])] {
        let mut client = open(&server, path, &bytes);
        assert_eq!(close_code(&answer_close(&mut client)), 1011);
    }
    // A trap ends its own connection only.
    let mut client = open(&server, "/ws", b"");
    send(&mut client, &masked(TEXT, b"trap"));
    closed(&mut client);

    send(&mut bystander, &masked(TEXT, b"here"));
    assert_eq!(receive(&mut bystander), (TEXT, b"here".to_vec()));
    send(&mut bystander, &masked(CLOSE, &close_payload(1000, "")));
    assert_eq!(close_code(&receive(&mut bystander).1), 1000);
    closed(&mut bystander);
    expected.push("closed 1000 b\"\" False".into());

    let summary = server.finish();
    let ends: Vec<_> = record(&summary)
        .into_iter()
        .filter(|line| line.starts_with("closed "))
        .collect();
    assert_eq!(ends, expected, "{summary}");
    assert_eq!(counter(&summary, "trapped"), 1, "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
}

/// Sends are whole or refused: a full queue is resumed by Writable, and an
/// impossible message is an error that leaves the WebSocket usable.
#[test]
fn sends_apply_back_pressure_and_reject_impossible_messages() {
    let server = Server::start(SOCKETS, &[]);
    let mut client = open(&server, "/ws", &masked(TEXT, b"huge"));
    assert_eq!(receive(&mut client), (TEXT, b"done".to_vec()));
    drop(client);

    let first = [
        masked(PING, b"first"),
        masked(PING, b"last"),
        masked(TEXT, b"flood"),
    ]
    .concat();
    let mut client = open(&server, "/ws", &first);
    // Only the latest ping has to be answered (RFC 6455 section 5.5.3).
    std::thread::sleep(Duration::from_millis(200));
    let (mut next, mut pongs) = (0, Vec::new());
    let close = loop {
        let (opcode, payload) = receive(&mut client);
        match opcode {
            TEXT => {
                assert!(payload.starts_with(format!("{next}:").as_bytes()));
                next += 1;
            }
            PONG => pongs.push(payload),
            _ => break payload,
        }
    };
    assert_eq!(next, 200);
    assert_eq!(pongs.last().unwrap(), b"last");
    assert_eq!(close, close_payload(4000, "flooded"));
    send(&mut client, &masked(CLOSE, &close));
    closed(&mut client);

    let mut client = get(&server, "GET", "/sseflood");
    let body = response(&mut client, false).body;
    assert_eq!(body.split(|byte| *byte == b'\n').count(), 401);
    assert!(body.starts_with(b"data: 0:"));

    let summary = server.finish();
    let errors: Vec<_> = record(&summary)[1..5]
        .iter()
        .map(|line| line.rsplit("ServerError.").next().unwrap())
        .collect();
    assert_eq!(
        errors,
        [
            "WebSocket(std.http.websocket.session.SessionError.TooLarge))",
            "WebSocket(std.http.websocket.session.SessionError.InvalidText))",
            "WebSocket(std.http.websocket.session.SessionError.OutOfRange))",
            "Sse(std.http.sse.SseError.Closed))",
        ],
        "{summary}"
    );
}

#[test]
fn event_streams_format_events_and_report_lost_clients() {
    let server = Server::start(SOCKETS, &[]);
    let mut client = get(&server, "GET", "/sse");
    let reply = response(&mut client, false);
    closed(&mut client);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-type"), Some("text/event-stream"));
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    assert_eq!(
        String::from_utf8(reply.body).unwrap(),
        "retry: 1500\n\nevent: greeting\nid: 7\ndata: one\ndata: two\n\n: note\ndata: last\n\n"
    );

    let mut client = get(&server, "HEAD", "/sse");
    let reply = response(&mut client, true);
    assert_eq!(reply.header("content-type"), Some("text/event-stream"));
    closed(&mut client);
    drop(client);

    let mut client = get(&server, "GET", "/quiet");
    let mut head = [0; 12];
    client.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"HTTP/1.1 200");
    // The server closes only after the handler has heard of the disconnect.
    client.get_ref().shutdown(Shutdown::Write).unwrap();
    client.read_to_end(&mut Vec::new()).unwrap();
    let summary = server.finish();
    assert_eq!(
        record(&summary),
        [
            "last 41",
            "streaming True",
            "Result[(), std.actor.http.server.ServerError].Err(std.actor.http.server.ServerError.Sse(std.http.sse.SseError.InvalidField))",
            "Result[(), std.actor.http.server.ServerError].Err(std.actor.http.server.ServerError.WebSocket(std.http.websocket.session.SessionError.Closed))",
            "last 41",
            "streaming False",
            "disconnected False",
        ],
        "{summary}"
    );
    assert_eq!(counter(&summary, "requests"), 3, "{summary}");
}

const LOST_CLIENTS: &str = r#"import socket, ssl, struct, sys, time
port, ca, secure = int(sys.argv[1]), sys.argv[2], sys.argv[3] == 'True'
def masked(op, data=b''):
    size = bytes([0x80 | len(data)]) if len(data) < 126 else b'\xfe' + struct.pack('>H', len(data))
    return bytes([0x80 | op]) + size + bytes(4) + data
def connect(path):
    raw = socket.socket()
    raw.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
    raw.settimeout(8)
    raw.connect(('127.0.0.1', port))
    s = raw
    if secure:
        s = ssl.create_default_context(cafile=ca).wrap_socket(raw, server_hostname='localhost')
    s.sendall((f'GET {path} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n'
               'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n').encode())
    head = b''
    while not head.endswith(b'\r\n\r\n'):
        head += s.recv(1)
    return s
def reset(s):
    s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack('ii', 1, 0))
    s.close()
def end_tcp(s):
    # Under TLS this omits close_notify.
    socket.socket.shutdown(s, socket.SHUT_WR)
    try:
        while s.recv(4096):
            pass
    except OSError:
        pass
    s.close()
def settle():
    # Replies on another connection follow the events that came before.
    s = connect('/hello')
    for _ in range(5):
        s.sendall(masked(9, b'?'))
        s.recv(100)
    s.sendall(masked(1, b'note settled') + masked(8, struct.pack('>H', 1000)))
    end_tcp(s)
# The handler holds the worker, the client resets, and then the handler sends.
s = connect('/ws')
s.sendall(masked(1, b'stall'))
time.sleep(0.1)
reset(s)
# Other connections run while that handler does, so wait it out.
time.sleep(0.5)
# Everything sent before the end arrives, and the client's own close code.
s = connect('/ws')
s.sendall(b''.join(masked(1, b'note %d' % i) for i in range(60)) + masked(8, struct.pack('>H', 3001)))
end_tcp(s)
settle()
# A client that never reads and then resets, with output waiting for it.
s = connect('/ws')
s.settimeout(0.5)
try:
    while True:
        s.sendall(masked(1, b'y' * 900))
except OSError:
    pass
reset(s)
settle()
"#;

/// However a client goes away, its handler gets what arrived and then one
/// final event, and the actor has not failed.
fn lost_clients(secure: &str) {
    let server = Server::start(SOCKETS, &[("secure", secure), ("timeout_ms", "30000u32")]);
    let output = Command::new("python3")
        .args([
            "-c",
            LOST_CLIENTS,
            &server.port.to_string(),
            &format!("{}/ca.pem", support::tls_fixtures()),
            secure,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        server.errors()
    );
    let summary = server.finish();
    let record = record(&summary);
    let count = |text| record.iter().filter(|line| **line == text).count();
    assert_eq!(count("upgraded True"), 3, "{summary}");
    assert_eq!(count("closed 1006 b\"\" False"), 2, "{summary}");
    let mut messages: Vec<_> = (0..60).map(|index| format!("note {index}")).collect();
    messages.push("closed 3001 b\"\" False".into());
    let received: Vec<_> = record
        .iter()
        .filter(|line| line.starts_with("closed 3001") || line.starts_with("note "))
        .filter(|line| **line != "note settled")
        .collect();
    assert_eq!(received, messages.iter().collect::<Vec<_>>(), "{summary}");
    assert_eq!(counter(&summary, "failed"), 0, "{summary}");
}

#[test]
fn lost_clients_end_with_one_event_after_their_messages() {
    lost_clients("False");
}

#[test]
fn lost_tls_clients_end_with_one_event_after_their_messages() {
    lost_clients("True");
}

/// Streams outlive the response deadline. Heartbeats keep them open and find
/// clients that stop answering.
#[test]
fn heartbeats_probe_quiet_connections() {
    let server = Server::start(
        SOCKETS,
        &[
            ("heartbeat_ms", "150u32"),
            ("response_timeout_ms", "200u32"),
            ("timeout_ms", "300u32"),
        ],
    );
    let mut stream = get(&server, "GET", "/quiet");
    let mut client = open(&server, "/ws", b"");
    for _ in 0..4 {
        assert_eq!(receive(&mut client), (PING, vec![]));
        send(&mut client, &masked(PONG, b""));
    }
    // The last ping goes unanswered.
    let start = Instant::now();
    assert_eq!(receive(&mut client), (PING, vec![]));
    closed(&mut client);
    assert!(start.elapsed() < WAIT / 2);

    let mut seen = Vec::new();
    let mut part = [0; 256];
    while String::from_utf8_lossy(&seen).matches(": \n").count() < 3 {
        let count = stream.read(&mut part).unwrap();
        assert!(count > 0);
        seen.extend_from_slice(&part[..count]);
    }
    let summary = server.finish();
    let record = record(&summary);
    assert!(record.contains(&"closed 1006 b\"\" False"), "{summary}");
    assert!(record.contains(&"stopping True"), "{summary}");
}

#[test]
fn the_longest_heartbeat_keeps_streams_open() {
    let server = Server::start(SOCKETS, &[("unlimited", "True")]);
    let mut stream = get(&server, "GET", "/quiet");
    let mut client = open(&server, "/ws", b"");
    std::thread::sleep(Duration::from_millis(200));
    send(&mut client, &masked(TEXT, b"stop"));
    assert_eq!(receive(&mut client), (TEXT, b"going".to_vec()));
    assert_eq!(close_code(&answer_close(&mut client)), 1001);
    assert_eq!(response(&mut stream, false).body, b"data: going\n\n");
    drop(stream);
    server.finish();
}

/// Shutdown tells each handler first, then closes what it left open. The
/// handler can start a shutdown from a WebSocket too.
#[test]
fn shutdown_lets_handlers_finish_and_closes_streams() {
    let server = Server::start(SOCKETS, &[]);
    let mut stream = get(&server, "GET", "/quiet");
    let mut other = open(&server, "/ws", b"");
    let mut client = open(&server, "/ws", &masked(TEXT, b"stop"));
    for client in [&mut other, &mut client] {
        assert_eq!(receive(client), (TEXT, b"going".to_vec()));
        assert_eq!(close_code(&answer_close(client)), 1001);
    }
    let reply = response(&mut stream, false);
    assert_eq!(reply.body, b"data: going\n\n");
    drop(stream);
    let summary = server.finish();
    let count = |text| {
        record(&summary)
            .iter()
            .filter(|line| **line == text)
            .count()
    };
    assert_eq!(count("stopping True"), 3, "{summary}");
    assert_eq!(count("closed 1001 b\"\" False"), 2, "{summary}");
    assert_eq!(counter(&summary, "requests"), 3, "{summary}");
}

/// Handlers of whole requests have no later events, so they cannot stream.
#[test]
fn whole_request_handlers_cannot_open_streams() {
    let handler = r#"import std.http.websocket.session

pub class App:
    pub def handle(self: &mut App, request: Request, response: &mut Response) -> Result[(), AppError]:
        socket = response.accept_websocket(&request.head, &std.http.websocket.session.config())
        stream = response.start_sse()
        text = f"{str.repr(&socket)?} {str.repr(&stream)?}"?
        response.send_text(200, &text)?
        Ok(())

def factory() -> Result[App, AppError]:
    Ok(App())

def run(listener: std.net.TcpListener, config: &std.actor.http.server.Config, stop: &CancellationToken) -> std.actor.http.server.Report:
    std.actor.http.server.serve(listener, factory, config, stop).unwrap()
"#;
    let server = Server::start(handler, &[]);
    let mut client = server.connect();
    send(&mut client, upgrade("/", KEY, "").as_bytes());
    let reply = response(&mut client, false);
    let text = String::from_utf8(reply.body).unwrap();
    assert_eq!(text.matches("ServerError.Unsupported").count(), 2, "{text}");
    server.finish();
}

const HOSTED_CLIENT: &str = r#"import os, socket, ssl, struct, sys
port, ca, secure = int(sys.argv[1]), sys.argv[2], sys.argv[3] == 'True'
def connect(request):
    s = socket.create_connection(('127.0.0.1', port), 8)
    if secure:
        s = ssl.create_default_context(cafile=ca).wrap_socket(s, server_hostname='localhost')
    s.sendall(request.encode())
    f = s.makefile('rb')
    status = f.readline()
    while f.readline() != b'\r\n':
        pass
    return s, f, status
def masked(op, data):
    return bytes([0x80 | op, 0xff]) + struct.pack('>Q', len(data)) + bytes(4) + data
def receive(f):
    out = b''
    while True:
        first, size = f.read(2)
        if size == 126: size, = struct.unpack('>H', f.read(2))
        elif size == 127: size, = struct.unpack('>Q', f.read(8))
        out += f.read(size)
        if first & 0x80: return out
upgrade = ('GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n'
           'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n')
open_sockets = [connect(upgrade) for _ in range(4)]
assert all(b' 101 ' in o[2] for o in open_sockets)
# A message of max_message bytes in frames of max_frame.
large = os.urandom(1 << 20)
for i, (s, f, _) in enumerate(open_sockets):
    for at in range(0, len(large), 65536):
        part = large[at:at + 65536]
        first = (2 if at == 0 else 0) | (0x80 if at + 65536 == len(large) else 0)
        s.sendall(bytes([first, 0xff]) + struct.pack('>Q', len(part)) + bytes(4) + part)
    assert receive(f) == large, i
s, f, status = connect('GET /sse HTTP/1.1\r\nHost: x\r\n\r\n')
assert b' 200 ' in status
assert f.read() == b'b\r\ndata: one\n\n\r\nb\r\ndata: two\n\n\r\n0\r\n\r\n'
s.close()
s, f, _ = connect('GET /stop HTTP/1.1\r\nHost: x\r\n\r\n')
assert f.read() == b'stopping'
s.close()
for s, f, _ in open_sockets:
    assert receive(f) == struct.pack('>H', 1001)
    s.sendall(bytes([0x88, 0x82]) + bytes(4) + struct.pack('>H', 1001))
    assert f.read() == b''
    s.close()
"#;

fn hosted(serve: &str, secure: &str) {
    let source = include_str!("fixtures/actor_http/hosted_sockets.plenty")
        .replace("FIXTURES", &support::tls_fixtures())
        .replace("SERVE", serve);
    let server = Server::start_program(&source);
    let output = Command::new("python3")
        .args([
            "-c",
            HOSTED_CLIENT,
            &server.port.to_string(),
            &format!("{}/ca.pem", support::tls_fixtures()),
            secure,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{serve}: {}\n{}",
        String::from_utf8_lossy(&output.stderr),
        server.errors()
    );
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 6, "{serve}: {summary}");
}

#[test]
fn streams_run_over_tls() {
    hosted(
        "report = server.serve_tls_events(listener, tls, factory, &config, &stop).unwrap()",
        "True",
    );
}

#[test]
fn streams_run_with_a_blocking_pool() {
    hosted(
        "drop(tls)
    pool = open_pool(&Limits(1, 1, 1, 128, 65536)).unwrap()
    report = server.serve_events_with_pool(listener, pooled, &config, &stop, &pool).unwrap()",
        "False",
    );
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn streams_run_on_parallel_workers() {
    hosted(
        "drop(tls)
    report = server.serve_events_parallel(listener, factory, &config, &stop, 2).unwrap()",
        "False",
    );
    hosted(
        "report = server.serve_tls_events_parallel(listener, tls, factory, &config, &stop, 2).unwrap()",
        "True",
    );
}

/// A handler can ask for Writable though none of its output was refused.
#[test]
fn a_requested_writable_event_arrives_once_in_a_later_turn() {
    for workers in ["0", "3"] {
        let server = Server::start(WRITABLE, &[("workers", workers)]);
        let mut client = open(&server, "/ws", b"");
        let mut expect = |command: &str, answers: &[(u8, &[u8])]| {
            send(&mut client, &masked(TEXT, command.as_bytes()));
            for (opcode, payload) in answers {
                assert_eq!(receive(&mut client), (*opcode, payload.to_vec()));
            }
        };
        // Nothing is unsent, and each event asks for the next.
        expect(
            "ask",
            &[
                (TEXT, b"writable 2"),
                (TEXT, b"writable 1"),
                (TEXT, b"writable 0"),
            ],
        );
        expect("writables", &[(TEXT, b"3")]);
        expect(
            "answer and ask",
            &[(TEXT, b"answered"), (TEXT, b"writable 0")],
        );
        let block = [b'x'; 600];
        let mut crowded = vec![(BINARY, &block[..]); 5];
        crowded.push((TEXT, b"writable 0"));
        expect("crowd and ask", &crowded);
        expect("writables", &[(TEXT, b"5")]);

        let mut client = get(&server, "GET", "/sseask");
        assert_eq!(
            response(&mut client, false).body,
            b"data: writable 2\n\ndata: writable 1\n\ndata: writable 0\n\n"
        );
        let summary = server.finish();
        assert_eq!(counter(&summary, "requests"), 2, "{summary}");
        assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    }
}

/// The client is told nothing; the operator finds the connection in the report.
#[test]
fn a_connection_whose_handler_cannot_be_made_counts_as_failed() {
    for workers in ["0", "3"] {
        for services in ["False", "True"] {
            let settings = [("workers", workers), ("services", services)];
            let server = Server::start(FACTORY_ERROR, &settings);
            for _ in 0..3 {
                closed(&mut server.connect());
            }
            let summary = server.finish();
            assert_eq!(counter(&summary, "failed"), 3, "{settings:?} {summary}");
            for name in ["requests", "rejected", "protocol_errors"] {
                assert_eq!(counter(&summary, name), 0, "{settings:?} {summary}");
            }
        }
    }
}

const WRITABLE_CLIENT: &str = r#"import http.client, socket, ssl, struct, sys
port, ctx = int(sys.argv[1]), ssl.create_default_context(cafile=sys.argv[2])
s = ctx.wrap_socket(socket.create_connection(('127.0.0.1', port), 8), server_hostname='localhost')
s.sendall(b'GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n'
          b'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n')
f = s.makefile('rb')
assert b' 101 ' in f.readline()
while f.readline() != b'\r\n':
    pass
def expect(command, *answers):
    s.sendall(bytes([0x81, 0x80 | len(command)]) + bytes(4) + command)
    for answer in answers:
        _, size = f.read(2)
        if size == 126: size, = struct.unpack('>H', f.read(2))
        got = f.read(size)
        assert got == answer, (command, got, answer)
for turn in range(1, 21):
    expect(b'ask', b'writable 2', b'writable 1', b'writable 0')
    expect(b'answer and ask', b'answered', b'writable 0')
    expect(b'crowd and ask', *[b'x' * 600] * 5, b'writable 0')
    expect(b'writables', b'%d' % (5 * turn))
s.close()
c = http.client.HTTPSConnection('localhost', port, context=ctx, timeout=8)
c.request('GET', '/sseask')
assert c.getresponse().read() == b'data: writable 2\n\ndata: writable 1\n\ndata: writable 0\n\n'
"#;

/// Under TLS, encrypted output can wait behind an empty queue.
#[test]
fn requested_writable_events_arrive_over_tls() {
    for workers in ["0", "3"] {
        let server = Server::start(WRITABLE, &[("workers", workers), ("secure", "True")]);
        let output = Command::new("python3")
            .args([
                "-c",
                WRITABLE_CLIENT,
                &server.port.to_string(),
                &format!("{}/ca.pem", support::tls_fixtures()),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{workers} workers: {}\n{}",
            String::from_utf8_lossy(&output.stderr),
            server.errors()
        );
        let summary = server.finish();
        assert_eq!(counter(&summary, "requests"), 2, "{summary}");
        assert_eq!(counter(&summary, "failed"), 0, "{summary}");
    }
}

const TRANSPORTS: [(&str, &str); 4] =
    [("False", "0"), ("True", "0"), ("False", "3"), ("True", "3")];

fn start_holding(secure: &str, workers: &str, more: &[(&str, &str)]) -> Server {
    let mut settings = vec![
        ("secure", secure),
        ("workers", workers),
        ("timeout_ms", "8000u32"),
        // The client waits for less time than this.
        ("response_timeout_ms", "20000u32"),
    ];
    settings.extend(more);
    Server::start(HOLD, &settings)
}

/// Returns what the client printed.
fn leave(server: &Server, secure: &str, scenario: &str) -> String {
    run_client(HOLD_CLIENT, server, secure, scenario)
}

fn run_client(client: &str, server: &Server, secure: &str, scenario: &str) -> String {
    let output = Command::new("python3")
        .args([
            "-c",
            client,
            &server.port.to_string(),
            &format!("{}/ca.pem", support::tls_fixtures()),
            secure,
            scenario,
        ])
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{scenario}, TLS {secure}: {errors}{}",
        server.errors()
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The handler goes on after its client has gone, and then ends as failed.
#[test]
fn a_held_response_outlasts_its_client() {
    for (secure, workers) in TRANSPORTS {
        let server = start_holding(secure, workers, &[]);
        let lost = [
            "/release",
            "/answer",
            "/let-go",
            "pipelined reset",
            "next request",
        ];
        for scenario in lost {
            leave(&server, secure, scenario);
        }
        // The usual event tells of a stream without a client.
        leave(&server, secure, "/stream");
        leave(&server, secure, "pipelined");
        let summary = server.finish();
        let label = format!("TLS {secure}, {workers} workers: {summary}");
        assert_eq!(counter(&summary, "failed"), lost.len() as i64, "{label}");
        assert_eq!(counter(&summary, "trapped"), 0, "{label}");
        assert!(summary.starts_with("events 2\n"), "{label}");
    }
}

/// `Response.disconnected` ends the handler's wait on another server, and with
/// it the loan from a pool.
#[test]
fn a_client_that_leaves_cancels_the_token_of_its_handler() {
    let authority = std::fs::read_to_string(format!("{}/ca.pem", support::tls_fixtures())).unwrap();
    let authority = format!("{authority:?}");
    for (secure, workers) in TRANSPORTS {
        let settings = [
            ("secure", secure),
            ("ca_pem", &authority),
            ("workers", workers),
            ("timeout_ms", "8000u32"),
            ("response_timeout_ms", "20000u32"),
        ];
        let server = Server::start(DISCONNECT, &settings);
        run_client(DISCONNECT_CLIENT, &server, secure, "");
        let summary = server.finish();
        let label = format!("TLS {secure}, {workers} workers: {summary}");
        assert!(summary.starts_with("lent 0 0\nwaiting 0 0\n"), "{label}");
        // The parallel report counts traps as failures only.
        let trapped = if workers == "0" { 3 } else { 0 };
        assert_eq!(counter(&summary, "trapped"), trapped, "{label}");
        assert_eq!(counter(&summary, "heaps"), 0, "{label}");
    }
}

/// A held handler learns of a loss from before its call, and a WebSocket
/// handler of one during its call.
#[test]
fn a_handler_of_events_sees_that_its_client_left() {
    for workers in ["0", "3"] {
        let server = Server::start(DISCONNECT_EVENTS, &[("workers", workers)]);
        let mut client = server.connect();
        send(&mut client, b"GET /hold HTTP/1.1\r\nHost: x\r\n\r\n");
        drop(client);
        std::thread::sleep(Duration::from_millis(600));
        let mut client = open(&server, "/socket", b"");
        send(&mut client, &masked(TEXT, b"wait"));
        std::thread::sleep(Duration::from_millis(100));
        drop(client);
        let summary = server.finish();
        assert!(summary.starts_with("events 112\n"), "{workers}: {summary}");
        assert_eq!(counter(&summary, "trapped"), 0, "{workers}: {summary}");
    }
}

/// Holding a response before the request is complete does nothing yet.
#[test]
fn a_response_is_not_held_before_its_request_is_complete() {
    for (secure, workers) in TRANSPORTS {
        let server = start_holding(secure, workers, &[]);
        leave(&server, secure, "early");
        let summary = server.finish();
        assert_eq!(counter(&summary, "failed"), 1, "{summary}");
    }
}

/// A client that breaks TLS is cut off at once, not when the handler ends.
#[test]
fn a_held_response_outlasts_broken_tls() {
    for workers in ["0", "3"] {
        let server = start_holding("True", workers, &[]);
        leave(&server, "True", "garbage");
        let summary = server.finish();
        assert_eq!(counter(&summary, "failed"), 1, "{summary}");
    }
}

/// A client that closes in order may or may not have its response lost.
#[test]
fn a_held_response_outlasts_a_client_that_closes() {
    for (secure, workers) in TRANSPORTS {
        let server = start_holding(secure, workers, &[]);
        leave(&server, secure, "close");
        leave(&server, secure, "goodbye");
        let summary = server.finish();
        assert!(counter(&summary, "failed") <= 2, "{summary}");
        assert_eq!(counter(&summary, "trapped"), 0, "{summary}");
    }
}

/// Nothing wakes the connection but the handler's own timers and messages.
#[test]
fn a_held_response_does_not_spin() {
    for secure in ["False", "True"] {
        for scenario in ["pipelined", "pipelined reset", "close", "goodbye"] {
            let server = start_holding(secure, "0", &[]);
            let turns: i64 = leave(&server, secure, scenario).trim().parse().unwrap();
            let summary = server.finish();
            // Each turn takes a timer and a message, and the client asks for
            // the turns on a new connection every 10 ms or more.
            let delivered = counter(&summary, "delivered");
            assert!(
                delivered < 2000 + 30 * turns,
                "{scenario}, TLS {secure}, {turns} turns: {summary}"
            );
        }
    }
}

#[test]
fn a_held_response_that_is_never_released_ends_at_its_timeout() {
    for (secure, workers) in TRANSPORTS {
        let timeout = [("response_timeout_ms", "1000u32")];
        let server = start_holding(secure, workers, &timeout);
        leave(&server, secure, "never");
        let summary = server.finish();
        assert_eq!(counter(&summary, "failed"), 1, "{summary}");
    }
    // The client's place in `capacity` is taken until then.
    for secure in ["False", "True"] {
        let settings = [("response_timeout_ms", "5000u32"), ("capacity", "2")];
        let server = start_holding(secure, "0", &settings);
        leave(&server, secure, "full");
        server.finish();
    }
}

#[test]
fn a_held_response_does_not_keep_a_server_running() {
    for (secure, workers) in TRANSPORTS {
        let slow = [("response_timeout_ms", "60000u32")];
        let server = start_holding(secure, workers, &slow);
        leave(&server, secure, "shutdown");
        let summary = server.finish();
        assert!(summary.starts_with("events 1\n"), "{summary}");
        assert_eq!(counter(&summary, "failed"), 1, "{summary}");

        // Never released: only the drain, of 2 s, ends it.
        let server = start_holding(secure, workers, &slow);
        leave(&server, secure, "left");
        let start = Instant::now();
        let summary = server.finish();
        assert!(start.elapsed() > Duration::from_secs(1), "{summary}");
        assert!(summary.starts_with("events 1\n"), "{summary}");
    }
}

//! `std.actor.webapp` channels over real sockets, frame by frame as
//! phoenix.js sends and receives them.
mod support;

use super::test_std_actor_http_server::{Reply, Server, closed, counter, response};
use super::test_std_http_websocket::{KEY, close_code, masked, read_frame, upgrade};
use std::collections::BTreeMap;
use std::io::{BufReader, Write};
use std::net::TcpStream;

const FIXTURE: &str = include_str!("fixtures/actor_webapp/channels.plenty");
const SERVICES: &str = include_str!("fixtures/actor_webapp/services.plenty");
const ORIGIN: &str = "Origin: http://127.0.0.1\r\n";
const SOCKET: &str = "/socket/websocket?vsn=2.0.0";
const TEXT: u8 = 1;
const CLOSE: u8 = 8;
/// Every topic is open to everyone.
const OPEN: &str = "settings.allow_anonymous(\"\").unwrap()";

type Client = BufReader<TcpStream>;

fn program(settings: &[&str]) -> String {
    FIXTURE.replace("# SETTINGS", &settings.join("\n    "))
}

fn start(settings: &[&str]) -> Server {
    Server::start_program(&program(settings))
}

fn handshake(server: &Server, path: &str, extra: &str) -> (Client, Reply) {
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(upgrade(path, KEY, extra).as_bytes())
        .unwrap();
    let reply = response(&mut client, false);
    (client, reply)
}

fn connect(server: &Server) -> Client {
    connect_with(server, SOCKET, "")
}

fn connect_with(server: &Server, path: &str, extra: &str) -> Client {
    let mut client = server.connect();
    let request = upgrade(path, KEY, &format!("{ORIGIN}{extra}"));
    client.get_mut().write_all(request.as_bytes()).unwrap();
    // A 101 has no body, as an answer to HEAD has none.
    let reply = response(&mut client, true);
    assert_eq!(reply.status, 101, "{path} {extra}");
    if extra.contains("Protocol") {
        assert_eq!(reply.header("sec-websocket-protocol"), Some("phoenix"));
    }
    client
}

fn say(client: &mut Client, frame: &str) {
    client
        .get_mut()
        .write_all(&masked(TEXT, frame.as_bytes()))
        .unwrap();
}

fn hear(client: &mut Client) -> String {
    let (last, opcode, is_masked, payload) = read_frame(client);
    let text = String::from_utf8_lossy(&payload).into_owned();
    assert!(last && !is_masked && opcode == TEXT, "{opcode}: {text}");
    text
}

/// Joins `topic` with its reference as the join reference, and reads the
/// reply and the fixture's first push.
fn join(client: &mut Client, id: &str, topic: &str) {
    say(
        client,
        &format!(r#"["{id}","{id}","{topic}","phx_join",{{}}]"#),
    );
    assert_eq!(hear(client), ok(id, id, topic, "{}"));
    let welcome = format!(r#"["{id}",null,"{topic}","welcome",{{}}]"#);
    assert_eq!(hear(client), welcome);
}

fn ok(join: &str, id: &str, topic: &str, response: &str) -> String {
    format!(r#"["{join}","{id}","{topic}","phx_reply",{{"status":"ok","response":{response}}}]"#)
}

/// An error reply; `join` is JSON.
fn error(join: &str, id: &str, topic: &str, reason: &str) -> String {
    format!(
        r#"[{join},"{id}","{topic}","phx_reply",{{"status":"error","response":{{"reason":"{reason}"}}}}]"#
    )
}

/// The next frame answers this heartbeat, so nothing else was waiting.
fn beat(client: &mut Client, id: &str) {
    say(
        client,
        &format!(r#"[null,"{id}","phoenix","heartbeat",{{}}]"#),
    );
    let reply = format!(r#"[null,"{id}","phoenix","phx_reply",{{"status":"ok","response":{{}}}}]"#);
    assert_eq!(hear(client), reply);
}

fn hear_close(client: &mut Client) -> u16 {
    let (_, opcode, _, payload) = read_frame(client);
    assert_eq!(opcode, CLOSE, "{}", String::from_utf8_lossy(&payload));
    // The server may have gone already.
    let _ = client.get_mut().write_all(&masked(CLOSE, &payload[..2]));
    closed(client);
    close_code(&payload)
}

/// Sends a frame every 10 ms until the server closes the socket.
fn until_closed(client: &mut Client, frame: &str) -> u16 {
    for _ in 0..500 {
        let sent = masked(TEXT, frame.as_bytes());
        let _ = client.get_mut().write_all(&sent);
        let (_, opcode, _, payload) = read_frame(client);
        if opcode == CLOSE {
            return close_code(&payload);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the socket stayed open");
}

fn page(server: &Server, path: &str) -> String {
    String::from_utf8(server.ask(path).body).unwrap()
}

/// The header with which phoenix.js sends its authToken: base64 as btoa makes
/// it, without padding.
fn auth(token: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for part in token.as_bytes().chunks(3) {
        let bits = part
            .iter()
            .fold(0, |bits, byte| bits << 8 | u32::from(*byte));
        let bits = bits << (8 * (3 - part.len()));
        for index in 0..=part.len() {
            text.push(LETTERS[(bits >> (18 - 6 * index)) as usize & 63] as char);
        }
    }
    format!("Sec-WebSocket-Protocol: phoenix, base64url.bearer.phx.{text}\r\n")
}

#[test]
fn a_client_joins_and_receives_replies() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    say(&mut client, r#"["1","3","room:a","echo",{"n":[1,"é"]}]"#);
    assert_eq!(
        hear(&mut client),
        ok("1", "3", "room:a", r#"{"n":[1,"é"]}"#)
    );
    say(&mut client, r#"["1","4","room:a","bad",{}]"#);
    assert_eq!(hear(&mut client), error("\"1\"", "4", "room:a", "no good"));
    say(&mut client, r#"["5","5","room:reply","phx_join",{}]"#);
    assert_eq!(hear(&mut client), ok("5", "5", "room:reply", "true"));
    // Pages are served beside the socket, by the same value.
    assert_eq!(page(&server, "/"), "a page");
    drop(client);
    assert_eq!(counter(&server.finish(), "trapped"), 0);
}

#[test]
fn leaving_and_joining_again_follow_phoenix() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    let bye = |id: &str| format!(r#"["{id}",null,"room:a","bye",{{}}]"#);
    let close = |id: &str| format!(r#"["{id}","{id}","room:a","phx_close",{{}}]"#);
    say(&mut client, r#"["1","1","room:a","echo",{}]"#);
    assert_eq!(
        hear(&mut client),
        error("null", "1", "room:a", "unmatched topic")
    );
    say(&mut client, r#"["1","2","other","phx_join",{}]"#);
    assert_eq!(
        hear(&mut client),
        error("null", "2", "other", "unmatched topic")
    );
    say(&mut client, r#"["1","3","room:a","phx_leave",{}]"#);
    assert_eq!(hear(&mut client), ok("1", "3", "room:a", "{}"));
    join(&mut client, "4", "room:a");
    // The second join ends the first, whose last broadcast it does not hear.
    say(&mut client, r#"["5","5","room:a","phx_join",{}]"#);
    assert_eq!(hear(&mut client), bye("4"));
    assert_eq!(hear(&mut client), close("4"));
    assert_eq!(hear(&mut client), ok("5", "5", "room:a", "{}"));
    assert_eq!(hear(&mut client), r#"["5",null,"room:a","welcome",{}]"#);
    say(&mut client, r#"["5","6","room:a","publish","room:a"]"#);
    assert_eq!(hear(&mut client), r#"["5",null,"room:a","message","news"]"#);
    // What the client sent for the first join is ignored.
    say(&mut client, r#"["4","6","room:a","echo",1]"#);
    say(&mut client, r#"["4","7","room:a","phx_leave",{}]"#);
    beat(&mut client, "8");
    say(&mut client, r#"[null,"9","room:a","echo",2]"#);
    assert_eq!(hear(&mut client), ok("5", "9", "room:a", "2"));
    say(&mut client, r#"["5","10","room:a","phx_leave",{}]"#);
    assert_eq!(hear(&mut client), bye("5"));
    assert_eq!(hear(&mut client), ok("5", "10", "room:a", "{}"));
    assert_eq!(hear(&mut client), close("5"));
    beat(&mut client, "11");
    drop(client);
    server.finish();
}

#[test]
fn a_channel_that_ends_is_announced_while_its_client_is_silent() {
    let server = start(&[OPEN]);
    let mut other = connect(&server);
    join(&mut other, "1", "room:a");
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    join(&mut client, "2", "room:b");
    let left = r#"[null,null,"room:a","left",null]"#;
    say(&mut client, r#"["1","3","room:a","phx_leave",{}]"#);
    assert_eq!(hear(&mut other), left);
    // The same when a rejoin is refused.
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    say(&mut client, r#"["2","2","room:a","phx_join","refuse"]"#);
    assert_eq!(hear(&mut other), left);
    for _ in 0..2 {
        hear(&mut client);
    }
    assert_eq!(hear(&mut client), error("\"2\"", "2", "room:a", "not you"));
    drop((client, other));
    server.finish();
}

/// Clients on each topic, with broadcasts, messages and departures.
fn talk(server: &Server) {
    let mut others: Vec<_> = (0..6).map(|_| connect(server)).collect();
    let mut client = connect(server);
    join(&mut client, "1", "room:a");
    for other in &mut others {
        join(other, "9", "room:a");
    }
    let shout = |n: i64| format!(r#"[null,null,"room:a","shout",{n}]"#);
    say(&mut client, r#"["1","2","room:a","shout",1]"#);
    say(&mut client, r#"["1","3","room:a","others",2]"#);
    say(&mut client, r#"["1","4","room:a","shout",3]"#);
    assert_eq!(hear(&mut client), shout(1));
    assert_eq!(hear(&mut client), shout(3));
    for other in &mut others {
        for n in 1..=3 {
            assert_eq!(hear(other), shout(n));
        }
    }
    // A message for the channels, which each passes on to its client.
    say(&mut client, r#"["1","5","room:a","publish","room:a"]"#);
    assert_eq!(hear(&mut client), r#"["1",null,"room:a","message","news"]"#);
    for other in &mut others {
        assert_eq!(hear(other), r#"["9",null,"room:a","message","news"]"#);
    }
    // Another topic, for as long as the channel asks.
    let news = r#"["9",null,"room:a","message","news"]"#;
    let last = &mut others[5];
    say(last, r#"["9","10","room:a","follow","elsewhere"]"#);
    assert_eq!(hear(last), ok("9", "10", "room:a", "{}"));
    say(last, r#"["9","11","room:a","publish","elsewhere"]"#);
    assert_eq!(hear(last), news);
    say(last, r#"["9","12","room:a","forget","elsewhere"]"#);
    assert_eq!(hear(last), ok("9", "12", "room:a", "{}"));
    say(last, r#"["9","13","room:a","publish","elsewhere"]"#);
    say(last, r#"["9","14","room:a","publish","room:a"]"#);
    assert_eq!(hear(last), news);
    beat(last, "15");
    // A lost client leaves, and can come back.
    drop(others);
    assert_eq!(hear(&mut client), r#"["1",null,"room:a","message","news"]"#);
    for _ in 0..6 {
        assert_eq!(hear(&mut client), r#"[null,null,"room:a","left",null]"#);
    }
    let mut again = connect(server);
    join(&mut again, "1", "room:a");
    say(&mut client, r#"["1","20","room:a","others",4]"#);
    assert_eq!(hear(&mut again), shout(4));
}

#[test]
fn channels_talk_through_topics() {
    let server = start(&[OPEN]);
    talk(&server);
    server.finish();
}

#[test]
fn channels_talk_across_workers_and_shards() {
    let source = program(&[OPEN, "settings.shards = 3"])
        .replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    talk(&server);
    let summary = server.finish();
    assert!(summary.contains("drained True"), "{summary}");
}

#[test]
fn a_refused_join_leaves_nothing_behind() {
    let server = start(&[OPEN]);
    let mut witness = connect(&server);
    join(&mut witness, "1", "room:a");
    let mut client = connect(&server);
    for (topic, reason) in [("room:refused", "not you"), ("room:broken", "join crashed")] {
        say(
            &mut client,
            &format!(r#"["1","1","{topic}","phx_join",{{}}]"#),
        );
        assert_eq!(hear(&mut client), error("\"1\"", "1", topic, reason));
        say(&mut client, &format!(r#"["1","2","{topic}","echo",1]"#));
        assert_eq!(
            hear(&mut client),
            error("null", "2", topic, "unmatched topic")
        );
        // The client is not subscribed, and the first thing the witness hears
        // is its own message.
        say(&mut witness, r#"["1","2","room:a","publish","room:a"]"#);
        assert_eq!(
            hear(&mut witness),
            r#"["1",null,"room:a","message","news"]"#
        );
        beat(&mut client, "3");
    }
    drop((client, witness));
    server.finish();
}

#[test]
fn a_failed_channel_ends_alone_and_a_trap_ends_its_socket() {
    let server = start(&[OPEN]);
    let mut other = connect(&server);
    join(&mut other, "1", "room:a");
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    join(&mut client, "2", "room:b");
    say(&mut client, r#"["1","3","room:a","fail",{}]"#);
    assert_eq!(hear(&mut client), r#"["1",null,"room:a","last words",{}]"#);
    let failed = r#"["1","1","room:a","phx_error",{"reason":"channel_crash"}]"#;
    assert_eq!(hear(&mut client), failed);
    say(&mut client, r#"["2","4","room:b","echo",1]"#);
    assert_eq!(hear(&mut client), ok("2", "4", "room:b", "1"));
    join(&mut client, "5", "room:a");
    say(&mut client, r#"["2","6","room:b","trap",{}]"#);
    closed(&mut client);
    say(&mut other, r#"["1","7","room:a","echo",1]"#);
    assert_eq!(hear(&mut other), ok("1", "7", "room:a", "1"));
    let mut back = connect(&server);
    join(&mut back, "1", "room:a");
    drop((client, other, back));
    assert_eq!(counter(&server.finish(), "trapped"), 1);
}

#[test]
fn another_site_cannot_open_the_socket() {
    let source = program(&[OPEN]).replace(NO_SESSIONS, SESSIONS);
    let server = Server::start_program(&source);
    let known = auth(&page(&server, "/token")) + &cookie(&server, "");
    for origin in ["", "Origin: http://evil.example\r\n", "Origin: null\r\n"] {
        let extra = format!("{origin}{known}");
        assert_eq!(handshake(&server, SOCKET, &extra).1.status, 403, "{origin}");
    }
    for query in ["", "?vsn=1.0.0"] {
        let path = format!("/socket/websocket{query}");
        assert_eq!(handshake(&server, &path, ORIGIN).1.status, 403, "{query}");
    }
    server.finish();
}

const NO_SESSIONS: &str = "const with_sessions: bool = False";
const SESSIONS: &str = "const with_sessions: bool = True";

/// The session cookie as a browser sends it back.
fn cookie(server: &Server, kind: &str) -> String {
    let line = page(server, &format!("/session{kind}"));
    format!("Cookie: {}\r\n", line.split(';').next().unwrap())
}

#[test]
fn tokens_and_sessions_give_a_socket_its_identity() {
    let source = program(&[OPEN]).replace(NO_SESSIONS, SESSIONS);
    let server = Server::start_program(&source);
    let token = |kind: &str| auth(&page(&server, &format!("/token{kind}")));
    let cookie = |kind: &str| cookie(&server, kind);
    let plain = format!("{SOCKET}&token={}", page(&server, "/token"));
    let ann = Ok("\"ann\"");
    let cases = [
        (SOCKET, String::new(), Ok("null")),
        (SOCKET, token(""), ann),
        (&plain, String::new(), ann),
        (SOCKET, token("/expired"), Ok("null")),
        (SOCKET, token("/other"), Err(403)),
        (SOCKET, auth(&(page(&server, "/token") + "x")), Err(403)),
        (SOCKET, auth("nonsense"), Err(403)),
        (SOCKET, token("").replace("phx.", "phx.*"), Err(400)),
        (SOCKET, cookie(""), ann),
        (SOCKET, cookie("/expired"), Ok("null")),
        (SOCKET, cookie("").replace("\r\n", "x\r\n"), Ok("null")),
        (SOCKET, cookie("") + &token(""), ann),
        (SOCKET, cookie("") + &token("/bob"), Err(403)),
        (SOCKET, cookie("/expired") + &token("/bob"), Ok("\"bob\"")),
        (SOCKET, cookie("") + &token("/expired"), ann),
        (SOCKET, cookie("") + &token("/other"), Err(403)),
    ];
    for (path, extra, expected) in cases {
        match expected {
            Err(status) => {
                let reply = handshake(&server, path, &format!("{ORIGIN}{extra}")).1;
                assert_eq!(reply.status, status, "{path} {extra}");
            }
            Ok(identity) => {
                let mut client = connect_with(&server, path, &extra);
                join(&mut client, "1", "room:a");
                say(&mut client, r#"["1","2","room:a","who",{}]"#);
                let reply = ok("1", "2", "room:a", identity);
                assert_eq!(hear(&mut client), reply, "{path} {extra}");
                // The others would hear it leave.
                say(&mut client, r#"["1","3","room:a","phx_leave",{}]"#);
                for _ in 0..3 {
                    hear(&mut client);
                }
            }
        }
    }
    server.finish();
}

#[test]
fn a_topic_needs_an_identity_unless_it_was_opened() {
    let server = start(&["settings.allow_anonymous(\"room:open\").unwrap()"]);
    for extra in [String::new(), auth(&page(&server, "/token/expired"))] {
        let mut client = connect_with(&server, SOCKET, &extra);
        for topic in ["room:a", "room:", "nonsense"] {
            say(
                &mut client,
                &format!(r#"["1","1","{topic}","phx_join",{{}}]"#),
            );
            assert_eq!(
                hear(&mut client),
                error("\"1\"", "1", topic, "unauthorized")
            );
        }
        join(&mut client, "2", "room:open:1");
    }
    let known = auth(&page(&server, "/token"));
    join(&mut connect_with(&server, SOCKET, &known), "1", "room:a");
    server.finish();
}

#[test]
fn a_socket_without_a_topic_is_closed() {
    let server = start(&[OPEN, "settings.idle = std.time.milliseconds(300u32)"]);
    let mut joined = connect(&server);
    join(&mut joined, "1", "room:a");
    let mut left = connect(&server);
    join(&mut left, "1", "room:a");
    say(&mut left, r#"["1","2","room:a","phx_leave",{}]"#);
    for _ in 0..3 {
        hear(&mut left);
    }
    assert_eq!(hear_close(&mut left), 4000);
    // Neither heartbeats nor refused joins keep a socket.
    for frame in [
        r#"[null,"1","phoenix","heartbeat",{}]"#,
        r#"["1","1","room:refused","phx_join",{}]"#,
        r#"["1","1","nonsense","phx_join",{}]"#,
    ] {
        assert_eq!(until_closed(&mut connect(&server), frame), 4000, "{frame}");
    }
    // This one is older than all of them.
    assert_eq!(hear(&mut joined), r#"[null,null,"room:a","left",null]"#);
    say(&mut joined, r#"["1","3","room:a","echo",1]"#);
    assert_eq!(hear(&mut joined), ok("1", "3", "room:a", "1"));
    drop(joined);
    server.finish();
}

#[test]
fn a_topic_that_is_too_long_is_refused_by_name() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    let long = format!("room:{}", "x".repeat(251));
    say(
        &mut client,
        &format!(r#"["2","2","{long}","phx_join",{{}}]"#),
    );
    let refused = error("\"2\"", "2", &long, "unmatched topic");
    assert_eq!(hear(&mut client), refused);
    beat(&mut client, "3");
    drop(client);
    server.finish();
}

#[test]
fn refused_joins_do_not_use_up_the_timers_of_others() {
    let server = start(&[
        OPEN,
        "settings.server.capacity = 4",
        "settings.max_events = 100000",
    ]);
    let mut client = connect(&server);
    for _ in 0..2000 {
        say(&mut client, r#"["1","1","room:refused","phx_join",{}]"#);
        assert_eq!(
            hear(&mut client),
            error("\"1\"", "1", "room:refused", "not you")
        );
    }
    let mut other = connect(&server);
    join(&mut other, "1", "room:a");
    join(&mut client, "2", "room:a");
    drop((client, other));
    server.finish();
}

#[test]
fn a_client_cannot_exceed_its_limits() {
    let server = start(&[
        OPEN,
        "settings.max_topics = 2",
        "settings.max_events = 6",
        "settings.interval = std.time.seconds(600u32)",
        "settings.max_message = 1000",
    ]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    join(&mut client, "2", "room:b");
    say(&mut client, r#"["3","3","room:c","phx_join",{}]"#);
    let refused = error("\"3\"", "3", "room:c", "too many channels joined");
    assert_eq!(hear(&mut client), refused);
    for id in ["4", "5", "6"] {
        beat(&mut client, id);
    }
    say(&mut client, r#"[null,"7","phoenix","heartbeat",{}]"#);
    assert_eq!(hear_close(&mut client), 1008);

    let mut client = connect(&server);
    let long = "x".repeat(1000);
    say(
        &mut client,
        &format!(r#"[null,"7","phoenix","heartbeat","{long}"]"#),
    );
    assert_eq!(hear_close(&mut client), 1009);
    for malformed in ["{}", "[]", "nonsense", r#"["1",null,"room:a",7,{}]"#] {
        let mut client = connect(&server);
        say(&mut client, malformed);
        assert_eq!(hear_close(&mut client), 1008, "{malformed}");
    }
    server.finish();
}

/// Reads bursts of 9000 until each of `rooms` is done, and one echo reply.
fn hear_bursts(client: &mut Client, rooms: usize) {
    let (mut bursts, mut done, mut replies) = ([0, 0], 0, 0);
    while done < rooms || replies < 1 {
        let frame = hear(client);
        if frame.contains("phx_reply") {
            replies += 1;
        } else if frame.contains("burst done") {
            done += 1;
        } else {
            assert!(frame.contains(r#""burst","xxx"#), "{frame}");
            bursts[usize::from(frame.contains("room:b"))] += 1;
        }
    }
    assert_eq!(bursts[..rooms], [9000, 9000][..rooms]);
}

#[test]
fn a_channel_continues_when_its_client_has_read() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    join(&mut client, "2", "room:b");
    // Both send far more than the output queue holds; the reply waits in line.
    say(&mut client, r#"["1","3","room:a","burst",9000]"#);
    say(&mut client, r#"["2","4","room:b","burst",9000]"#);
    say(&mut client, r#"["2","5","room:b","echo",1]"#);
    hear_bursts(&mut client, 2);
    beat(&mut client, "6");
    // The same from within a join.
    let mut client = connect(&server);
    say(&mut client, r#"["1","1","room:eager","phx_join",{}]"#);
    assert_eq!(hear(&mut client), ok("1", "1", "room:eager", "{}"));
    assert_eq!(hear(&mut client), r#"["1",null,"room:eager","welcome",{}]"#);
    say(&mut client, r#"["1","2","room:eager","echo",1]"#);
    hear_bursts(&mut client, 1);
    drop(client);
    server.finish();
}

/// Broadcasts far more than an idle client's buffers hold, and returns that
/// client's first frame after the broadcasts it still received.
fn overwhelm(server: &Server, topic: &str) -> (Client, Client, String) {
    const COUNT: usize = 400;
    let mut slow = connect(server);
    join(&mut slow, "1", topic);
    let mut healthy = connect(server);
    join(&mut healthy, "1", topic);
    let text = "x".repeat(60000);
    for n in 0..COUNT {
        say(
            &mut healthy,
            &format!(r#"["1","2","{topic}","shout","{n}-{text}"]"#),
        );
        let start = format!(r#"[null,null,"{topic}","shout","{n}-"#);
        assert!(hear(&mut healthy).starts_with(&start));
    }
    for n in 0..COUNT {
        let frame = hear(&mut slow);
        if !frame.contains("shout") {
            return (slow, healthy, frame);
        }
        // In order, without a gap.
        assert!(frame.starts_with(&format!(r#"[null,null,"{topic}","shout","{n}-"#)));
    }
    panic!("the client was never slow");
}

#[test]
fn a_slow_client_loses_its_channel_once_and_no_one_waits_for_it() {
    let server = start(&[OPEN, "settings.max_events = 100000"]);
    let (mut slow, mut healthy, frame) = overwhelm(&server, "room:a");
    let failed = r#"["1","1","room:a","phx_error",{"reason":"channel_crash"}]"#;
    assert_eq!(frame, failed);
    // Nothing more until it joins again.
    beat(&mut slow, "3");
    join(&mut slow, "4", "room:a");
    say(&mut healthy, r#"["1","5","room:a","others",1]"#);
    assert_eq!(hear(&mut slow), r#"[null,null,"room:a","shout",1]"#);
    drop((slow, healthy));
    server.finish();
}

#[test]
fn a_channel_can_ask_to_be_told_of_losses() {
    let server = start(&[OPEN, "settings.max_events = 100000"]);
    let (mut slow, mut healthy, frame) = overwhelm(&server, "room:tolerant");
    assert_eq!(frame, r#"["1",null,"room:tolerant","missed",{}]"#);
    say(&mut healthy, r#"["1","5","room:tolerant","others",1]"#);
    assert_eq!(hear(&mut slow), r#"[null,null,"room:tolerant","shout",1]"#);
    drop((slow, healthy));
    server.finish();
}

#[test]
fn stopping_closes_every_socket() {
    let server = start(&[OPEN]);
    let clients: Vec<_> = (0..4)
        .map(|_| {
            let mut client = connect(&server);
            join(&mut client, "1", "room:a");
            // Reads on while the server stops.
            std::thread::spawn(move || {
                loop {
                    let (_, opcode, _, payload) = read_frame(&mut client);
                    if opcode == CLOSE {
                        let _ = client.get_mut().write_all(&masked(CLOSE, &payload[..2]));
                        return close_code(&payload);
                    }
                }
            })
        })
        .collect();
    server.finish();
    for client in clients {
        assert_eq!(client.join().unwrap(), 1001);
    }
}

/// Asks the tally until it answers, since what is sent while it restarts can
/// be lost. Returns its total.
fn ask_until_answered(client: &mut Client) -> String {
    for _ in 0..500 {
        say(client, r#"["1","2","room:a","add",0]"#);
        say(client, r#"[null,"3","phoenix","heartbeat",{}]"#);
        let mut total = None;
        loop {
            let frame = hear(client);
            if frame.contains("total") {
                total = Some(frame);
            } else if frame.contains("phoenix") {
                break;
            }
        }
        if let Some(total) = total {
            return total;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the service never answered");
}

fn use_services(server: &Server) {
    let mut client = connect(server);
    let mut other = connect(server);
    for client in [&mut client, &mut other] {
        say(client, r#"["1","1","room:a","phx_join",{}]"#);
        assert_eq!(hear(client), ok("1", "1", "room:a", "{}"));
    }
    let total = |n: i64| format!(r#"["1",null,"room:a","total",{n}]"#);
    // Only the channel that asked hears the answer.
    say(&mut client, r#"["1","2","room:a","add",5]"#);
    assert_eq!(hear(&mut client), total(5));
    say(&mut client, r#"["1","3","room:a","mirror",7]"#);
    assert_eq!(hear(&mut client), total(7));
    beat(&mut other, "2");
    say(&mut other, r#"["1","3","room:a","publish",2]"#);
    say(&mut other, r#"["1","4","room:a","nobody",2]"#);
    let (mut counted, mut refused) = (false, false);
    while !(counted && refused) {
        match hear(&mut other) {
            frame if frame == r#"[null,null,"room:a","counted",7]"# => counted = true,
            frame => {
                assert_eq!(frame, error("\"1\"", "4", "room:a", "unknown service"));
                refused = true;
            }
        }
    }
    assert_eq!(hear(&mut client), r#"[null,null,"room:a","counted",7]"#);
    say(&mut client, r#"["1","5","room:a","tick",3]"#);
    for client in [&mut client, &mut other] {
        assert_eq!(hear(client), r#"[null,null,"room:a","tick",3]"#);
    }
    // A failed service starts afresh, and subscribes again.
    for ending in ["fail", "trap"] {
        say(&mut client, &format!(r#"["1","6","room:a","{ending}",0]"#));
        assert_eq!(ask_until_answered(&mut client), total(0));
        say(&mut other, r#"["1","7","room:a","publish",4]"#);
        let counted = r#"[null,null,"room:a","counted",4]"#;
        assert_eq!(hear(&mut other), counted);
        // Answers to the questions repeated above may come first.
        loop {
            let frame = hear(&mut client);
            if frame != total(0) {
                assert_eq!(frame, counted);
                break;
            }
        }
    }
}

#[test]
fn channels_use_the_services_of_the_application() {
    let server = Server::start_program(SERVICES);
    use_services(&server);
    server.finish();
}

#[test]
fn services_work_across_workers() {
    let source = SERVICES.replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    use_services(&server);
    server.finish();
}

/// Who is present, kept as phoenix.js's Presence class keeps it: a diff does
/// nothing for a reference it knows, and one that comes before the state is
/// used after it.
#[derive(Default)]
struct Here {
    synced: bool,
    early: Vec<serde_json::Value>,
    metas: BTreeMap<String, Vec<serde_json::Value>>,
}

impl Here {
    fn join(&mut self, joins: &serde_json::Value) {
        for (key, shown) in joins.as_object().unwrap() {
            let metas = self.metas.entry(key.clone()).or_default();
            for meta in shown["metas"].as_array().unwrap() {
                metas.retain(|known| known["phx_ref"] != meta["phx_ref"]);
                metas.push(meta.clone());
            }
        }
    }

    fn diff(&mut self, diff: &serde_json::Value) {
        self.join(&diff["joins"]);
        for (key, shown) in diff["leaves"].as_object().unwrap() {
            if let Some(metas) = self.metas.get_mut(key) {
                let gone = shown["metas"].as_array().unwrap();
                metas.retain(|known| !gone.iter().any(|meta| meta["phx_ref"] == known["phx_ref"]));
            }
        }
        self.metas.retain(|_, metas| !metas.is_empty());
    }

    /// Takes a presence frame; false for any other.
    fn take(&mut self, frame: &str) -> bool {
        let frame: serde_json::Value = serde_json::from_str(frame).unwrap();
        match frame[3].as_str().unwrap() {
            "presence_state" => {
                self.metas.clear();
                self.join(&frame[4]);
                self.synced = true;
                for diff in std::mem::take(&mut self.early) {
                    self.diff(&diff);
                }
            }
            "presence_diff" if self.synced => self.diff(&frame[4]),
            "presence_diff" => self.early.push(frame[4].clone()),
            _ => return false,
        }
        true
    }

    /// Each presence as `key:meta`, without the reference.
    fn shown(&self) -> String {
        let mut shown = Vec::new();
        for (key, metas) in &self.metas {
            for meta in metas {
                let mut meta = meta.clone();
                meta.as_object_mut().unwrap().remove("phx_ref");
                shown.push(format!("{key}:{meta}"));
            }
        }
        shown.sort();
        shown.join(" ")
    }

    /// Reads presence frames until exactly `expected` are shown, past the last
    /// broadcasts of channels that ended. The client's read timeout is the
    /// deadline.
    fn until(&mut self, client: &mut Client, expected: &str) {
        while !self.synced || self.shown() != expected {
            let frame = hear(client);
            assert!(
                self.take(&frame) || frame.contains(r#""left""#),
                "{frame}, waiting for {expected:?}"
            );
        }
    }

    /// Asks for `event` and reads to its reply, through presence frames.
    fn ask(&mut self, client: &mut Client, join: &str, event: &str, payload: &str) -> String {
        say(
            client,
            &format!(r#"["{join}","77","room:a","{event}",{payload}]"#),
        );
        loop {
            let frame = hear(client);
            if !self.take(&frame) {
                return frame;
            }
        }
    }
}

/// Clients come, change and go in each way there is.
fn attend(server: &Server) {
    let done = |join: &str| ok(join, "77", "room:a", "{}");
    let mut first = connect(server);
    join(&mut first, "1", "room:a");
    let mut seen = Here::default();
    assert_eq!(seen.ask(&mut first, "1", "watch", "0"), done("1"));
    seen.until(&mut first, "");
    // One who shows itself also sees the others.
    let mut second = connect(server);
    join(&mut second, "2", "room:a");
    let mut also = Here::default();
    let ann = r#"["ann",{"at":"desk"}]"#;
    assert_eq!(also.ask(&mut second, "2", "track", ann), done("2"));
    seen.until(&mut first, r#"ann:{"at":"desk"}"#);
    also.until(&mut second, r#"ann:{"at":"desk"}"#);
    // The same key again replaces the metadata; on another socket it adds.
    let ann = r#"["ann",{"at":"door"}]"#;
    assert_eq!(also.ask(&mut second, "2", "track", ann), done("2"));
    seen.until(&mut first, r#"ann:{"at":"door"}"#);
    let ann = r#"["ann",{"at":"home"}]"#;
    assert_eq!(seen.ask(&mut first, "1", "track", ann), done("1"));
    let both = r#"ann:{"at":"door"} ann:{"at":"home"}"#;
    seen.until(&mut first, both);
    also.until(&mut second, both);
    assert_eq!(seen.ask(&mut first, "1", "untrack", r#""ann""#), done("1"));
    let door = r#"ann:{"at":"door"}"#;
    seen.until(&mut first, door);
    // Someone who comes later gets the state. A refused join shows nobody.
    let mut third = connect(server);
    say(&mut third, r#"["1","1","room:refused","phx_join",{}]"#);
    hear(&mut third);
    join(&mut third, "3", "room:a");
    let mut late = Here::default();
    assert_eq!(late.ask(&mut third, "3", "watch", "0"), done("3"));
    late.until(&mut third, door);
    // Leaving, failing, joining again and a lost connection each end
    // what the channel showed.
    let bob = r#"["bob",{}]"#;
    let with_bob = r#"ann:{"at":"door"} bob:{}"#;
    let ends: [&dyn Fn(&mut Client); 4] = [
        &|client| say(client, r#"["5","6","room:a","phx_leave",{}]"#),
        &|client| say(client, r#"["5","6","room:a","fail",{}]"#),
        &|client| say(client, r#"["6","6","room:a","phx_join",{}]"#),
        &|client| client.get_ref().shutdown(std::net::Shutdown::Both).unwrap(),
    ];
    for end in ends {
        let mut brief = connect(server);
        join(&mut brief, "5", "room:a");
        let mut own = Here::default();
        assert_eq!(own.ask(&mut brief, "5", "track", bob), done("5"));
        late.until(&mut third, with_bob);
        end(&mut brief);
        late.until(&mut third, door);
    }
}

#[test]
fn presence_follows_who_is_there() {
    let server = start(&[OPEN]);
    attend(&server);
    server.finish();
}

#[test]
fn presence_spans_workers_and_shards() {
    let source = program(&[OPEN, "settings.shards = 3"])
        .replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    attend(&server);
    let summary = server.finish();
    assert!(summary.contains("drained True"), "{summary}");
}

#[test]
fn presences_are_limited_and_can_be_off() {
    let reason = |text| error("\"1\"", "77", "room:a", text);
    let server = start(&[OPEN, "settings.max_tracks = 2"]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    let mut here = Here::default();
    for pair in [r#"["",{}]"#, r#"["ann",1]"#, r#"["ann",{"phx_ref":"1"}]"#] {
        let reply = here.ask(&mut client, "1", "track", pair);
        assert_eq!(reply, reason("invalid"), "{pair}");
    }
    for pair in [r#"["ann",{}]"#, r#"["bob",{}]"#, r#"["ann",{"n":1}]"#] {
        let reply = here.ask(&mut client, "1", "track", pair);
        assert_eq!(reply, ok("1", "77", "room:a", "{}"), "{pair}");
    }
    let reply = here.ask(&mut client, "1", "track", r#"["cat",{}]"#);
    assert_eq!(reply, reason("too many"));
    here.until(&mut client, r#"ann:{"n":1} bob:{}"#);
    // One that was given up makes room.
    here.ask(&mut client, "1", "untrack", r#""bob""#);
    let reply = here.ask(&mut client, "1", "track", r#"["cat",{}]"#);
    assert_eq!(reply, ok("1", "77", "room:a", "{}"));
    here.until(&mut client, r#"ann:{"n":1} cat:{}"#);
    drop(client);
    server.finish();

    let server = start(&[OPEN, "settings.presence = Nothing"]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    let reply = here.ask(&mut client, "1", "track", r#"["ann",{}]"#);
    assert_eq!(reply, reason("off"));
    assert_eq!(here.ask(&mut client, "1", "watch", "0"), reason("off"));
    drop(client);
    server.finish();
}

#[test]
fn a_full_topic_refuses_a_presence_and_leases_are_renewed() {
    let server = start(&[
        OPEN,
        "mut few = std.actor.webapp.presence.limits()",
        "few.entries = 1",
        "few.lease = std.time.seconds(1u32)",
        "settings.presence = Some(few)",
    ]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    let mut here = Here::default();
    here.ask(&mut client, "1", "track", r#"["ann",{}]"#);
    here.until(&mut client, "ann:{}");
    let mut other = connect(&server);
    join(&mut other, "2", "room:a");
    let mut seen = Here::default();
    seen.ask(&mut other, "2", "track", r#"["bob",{}]"#);
    let refused = loop {
        let frame = hear(&mut other);
        if !seen.take(&frame) {
            break frame;
        }
    };
    assert_eq!(refused, r#"["2",null,"room:a","untracked","bob"]"#);
    seen.until(&mut other, "ann:{}");
    // Silence for three leases: nobody is shown as gone, even for a moment.
    std::thread::sleep(std::time::Duration::from_secs(3));
    say(&mut other, r#"["2","9","room:a","echo",1]"#);
    loop {
        let frame = hear(&mut other);
        if !seen.take(&frame) {
            assert_eq!(frame, ok("2", "9", "room:a", "1"));
            break;
        }
        assert_eq!(seen.shown(), "ann:{}");
    }
    // An actor that trapped cannot say so; its lease ends instead.
    say(&mut client, r#"["1","9","room:a","trap",{}]"#);
    seen.until(&mut other, "");
    drop(other);
    server.finish();
}

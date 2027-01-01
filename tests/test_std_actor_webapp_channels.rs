//! `std.actor.webapp` channels over real sockets, frame by frame as
//! phoenix.js sends and receives them.
mod support;

use super::test_std_actor_http_server::{Reply, Server, WAIT, closed, counter, response};
use super::test_std_http_websocket::{KEY, close_code, masked, read_frame, upgrade};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;

const FIXTURE: &str = include_str!("fixtures/actor_webapp/channels.plenty");
const SERVICES: &str = include_str!("fixtures/actor_webapp/services.plenty");
const ORIGIN: &str = "Origin: http://127.0.0.1\r\n";
const SOCKET: &str = "/socket/websocket?vsn=2.0.0";
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;
/// Every topic is open to everyone.
const OPEN: &str = "settings.allow_anonymous(\"\").unwrap()";

/// A slow machine may not read in time for the default write timeout.
const PATIENT: &str = "settings.server.write_timeout = std.time.seconds(120u32)";

/// For tests of the stop itself. The fixtures drain for a second, which a slow
/// machine may need for a client that does answer.
const GRACEFUL: &str = "settings.server.drain_timeout = std.time.seconds(5u32)";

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

/// The next message. Answers pings, as a browser does: the server sends them
/// to a client that has been silent.
fn hear(client: &mut Client) -> String {
    let mut message = Vec::new();
    loop {
        let (last, opcode, is_masked, payload) = read_frame(client);
        if opcode == PING {
            client.get_mut().write_all(&masked(PONG, &payload)).unwrap();
            continue;
        }
        // A large message comes in fragments.
        let expected = if message.is_empty() { TEXT } else { 0 };
        assert!(
            !is_masked && opcode == expected,
            "{opcode}: {}",
            String::from_utf8_lossy(&payload)
        );
        message.extend(payload);
        if last {
            return String::from_utf8_lossy(&message).into_owned();
        }
    }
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
    let source = program(&[OPEN, GRACEFUL, "settings.shards = 3"])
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
fn a_channel_knows_the_session_apart_from_the_identity() {
    let source = program(&[OPEN]).replace(NO_SESSIONS, SESSIONS);
    let server = Server::start_program(&source);
    let with_token = auth(&page(&server, "/token"));
    for (extra, name) in [(cookie(&server, ""), "\"ann\""), (with_token, "null")] {
        let mut client = connect_with(&server, SOCKET, &extra);
        // A topic of its own, where nobody else is heard.
        let topic = format!("room:{}", name.len());
        join(&mut client, "1", &topic);
        say(
            &mut client,
            &format!(r#"["1","2","{topic}","session",{{}}]"#),
        );
        assert_eq!(hear(&mut client), ok("1", "2", &topic, name));
    }
    server.finish();
}

#[test]
fn channels_answer_in_every_form() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    let mut asked = |frame: &str, answers: &[&str]| {
        say(&mut client, frame);
        for answer in answers {
            assert_eq!(hear(&mut client), *answer, "{frame}");
        }
    };
    asked(
        r#"["1","1","room:encoded","phx_join",{}]"#,
        &[
            &ok("1", "1", "room:encoded", "[1]"),
            r#"["1",null,"room:encoded","welcome",{}]"#,
        ],
    );
    asked(
        r#"["1","1","room:refused in detail","phx_join",{}]"#,
        &[r#"["1","1","room:refused in detail","phx_reply",{"status":"error","response":7}]"#],
    );
    asked(
        r#"["1","2","room:encoded","bad in detail",[true]]"#,
        &[r#"["1","2","room:encoded","phx_reply",{"status":"error","response":[true]}]"#],
    );
    // A second reply to one request is refused.
    asked(
        r#"["1","3","room:encoded","twice",5]"#,
        &[
            &ok("1", "3", "room:encoded", "5"),
            r#"["1",null,"room:encoded","again",false]"#,
        ],
    );
    say(&mut client, r#"["1","4","room:encoded","binary",{}]"#);
    let (last, opcode, _, payload) = read_frame(&mut client);
    assert!(last && opcode == BINARY);
    assert_eq!(payload, b"\x00\x01\x0c\x051room:encodedbytes\xff\x00\xfe");
    server.finish();
}

#[test]
fn a_binary_push_is_answered_in_binary() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    let push = b"\x00\x01\x01\x06\x0512room:abytes\xff\x00\xfe";
    client.get_mut().write_all(&masked(BINARY, push)).unwrap();
    let (last, opcode, _, payload) = read_frame(&mut client);
    assert!(last && opcode == BINARY);
    assert_eq!(payload, b"\x01\x01\x01\x06\x0212room:aok\xff\x00\xfe");
    server.finish();
}

#[test]
fn a_channel_knows_what_fits_a_frame() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    say(&mut client, r#"["1","2","room:a","largest",{}]"#);
    let most = hear(&mut client);
    // server.pending_output is 264 KiB, less what is kept for control frames
    // and for the longest topic and references.
    let size = most.len();
    assert!(
        size > 264 * 1024 - 256 - 5120 && size <= 264 * 1024 - 256,
        "{size}"
    );
    assert_eq!(hear(&mut client), r#"["1",null,"room:a","too large",true]"#);
    beat(&mut client, "3");
    server.finish();
}

#[test]
fn a_frame_made_once_reaches_every_client_or_the_others() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    let mut other = connect(&server);
    join(&mut client, "1", "room:a");
    join(&mut other, "9", "room:a");
    say(&mut client, r#"["1","2","room:a","post",{}]"#);
    let all = r#"[null,null,"room:a","post",1]"#;
    assert_eq!(hear(&mut client), all);
    assert_eq!(hear(&mut other), all);
    assert_eq!(hear(&mut other), r#"[null,null,"room:a","post",[2]]"#);
    beat(&mut client, "3");
    server.finish();
}

#[test]
fn a_channel_continues_to_publish_when_there_is_room() {
    // More than Config.max_tasks, which one event cannot publish.
    const MANY: usize = 200;
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    let mut other = connect(&server);
    join(&mut client, "1", "room:b");
    join(&mut other, "9", "room:a");
    say(
        &mut client,
        &format!(r#"["1","2","room:b","publish many",{MANY}]"#),
    );
    assert_eq!(hear(&mut client), r#"["1",null,"room:b","published",{}]"#);
    for _ in 0..MANY {
        let message = r#"["9",null,"room:a","message","one of many"]"#;
        assert_eq!(hear(&mut other), message);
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
        // Three joins count as four each.
        "settings.max_events = 15",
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

/// Many small values cost far more memory than their text.
#[test]
fn a_message_with_too_many_values_is_refused_and_the_socket_stays() {
    let server = start(&[OPEN, "settings.max_values = Positive.try_from(8).unwrap()"]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    say(&mut client, r#"["1","2","room:a","echo",[1,2,3,4,5,6,7]]"#);
    let kept = r#"["1","2","room:a","phx_reply",{"status":"ok","response":[1,2,3,4,5,6,7]}]"#;
    assert_eq!(hear(&mut client), kept);
    let many = format!("[{}1]", "1,".repeat(200));
    say(&mut client, &format!(r#"["1","3","room:a","echo",{many}]"#));
    assert_eq!(
        hear(&mut client),
        error("\"1\"", "3", "room:a", "too many values")
    );
    say(
        &mut client,
        &format!(r#"["2","2","room:b","phx_join",{many}]"#),
    );
    assert_eq!(
        hear(&mut client),
        error("\"2\"", "2", "room:b", "too many values")
    );
    beat(&mut client, "4");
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
    let server = start(&[OPEN, "settings.max_events = 100000", PATIENT]);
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
    let server = start(&[OPEN, "settings.max_events = 100000", PATIENT]);
    let (mut slow, mut healthy, frame) = overwhelm(&server, "room:tolerant");
    let missed = r#"["1",null,"room:tolerant","missed",{}]"#;
    assert_eq!(frame, missed);
    // Delivery can resume during the burst, then fall behind again. Drain
    // through an echo reply before testing a fresh broadcast.
    say(&mut slow, r#"["1","4","room:tolerant","echo",{}]"#);
    let mut next = hear(&mut slow);
    while next == missed || next.starts_with(r#"[null,null,"room:tolerant","shout",""#) {
        next = hear(&mut slow);
    }
    assert_eq!(next, ok("1", "4", "room:tolerant", "{}"));
    say(&mut healthy, r#"["1","5","room:tolerant","others",1]"#);
    assert_eq!(hear(&mut slow), r#"[null,null,"room:tolerant","shout",1]"#);
    drop((slow, healthy));
    server.finish();
}

#[test]
fn a_client_that_stops_reading_is_closed_after_the_default_write_timeout() {
    let server = start(&[OPEN, "settings.max_events = 100000"]);
    let mut stalled = connect(&server);
    join(&mut stalled, "1", "room:tolerant");
    say(
        &mut stalled,
        r#"["1","2","room:tolerant","track",["ann",{}]]"#,
    );
    hear_until(&mut stalled, "phx_reply");
    let mut healthy = connect(&server);
    join(&mut healthy, "1", "room:tolerant");
    say(&mut healthy, r#"["1","2","room:tolerant","watch",0]"#);
    hear_until(&mut healthy, "\"ann\"");
    // Presence shows whether the server holds the connection.
    let text = "x".repeat(60000);
    let start = std::time::Instant::now();
    loop {
        say(
            &mut healthy,
            &format!(r#"["1","2","room:tolerant","shout","{text}"]"#),
        );
        let frame = hear(&mut healthy);
        if frame.contains("presence_diff") {
            assert!(frame.contains(r#""leaves":{"ann""#), "{frame}");
            break;
        }
        assert!(start.elapsed().as_secs() < 60, "it was never closed");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(start.elapsed().as_secs() >= 9);
    drop((stalled, healthy));
    server.finish();
}

#[test]
fn stopping_closes_every_socket() {
    let server = start(&[OPEN, GRACEFUL]);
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

/// The services fixture with settings, `SERVICES` otherwise.
fn services(settings: &[&str]) -> String {
    let source = SERVICES.replace("# SETTINGS", &settings.join("\n    "));
    assert_ne!(source, SERVICES);
    source
}

fn enter(client: &mut Client, topic: &str) {
    say(client, &format!(r#"["1","1","{topic}","phx_join",{{}}]"#));
    assert_eq!(hear(client), ok("1", "1", topic, "{}"));
}

/// Asks a service for a number and returns it, without other frames. Nothing
/// if the channel failed.
fn try_ask(client: &mut Client, topic: &str, event: &str, n: i64) -> Option<i64> {
    say(client, &format!(r#"["1","9","{topic}","{event}",{n}]"#));
    let start = format!(r#"["1",null,"{topic}","total","#);
    loop {
        let frame = hear(client);
        if let Some(rest) = frame.strip_prefix(&start) {
            return Some(rest.trim_end_matches(']').parse().unwrap());
        }
        if frame.contains("phx_error") {
            return None;
        }
    }
}

fn ask(client: &mut Client, topic: &str, event: &str, n: i64) -> i64 {
    try_ask(client, topic, event, n).expect("the channel failed")
}

#[test]
fn an_answer_that_never_fits_holds_up_no_other_client() {
    let server = Server::start_program(SERVICES);
    let mut client = connect(&server);
    let mut other = connect(&server);
    enter(&mut client, "room:a");
    enter(&mut other, "room:a");
    // More than the heap of a connection can hold.
    say(&mut client, r#"["1","2","room:a","big",5000000]"#);
    let sent = std::time::Instant::now();
    assert_eq!(ask(&mut other, "room:a", "add", 1), 1);
    let dropped = ask(&mut other, "room:a", "unsent", 0);
    assert!(dropped == 0 || sent.elapsed().as_millis() >= 900);
    // Answers to the same connection follow once that one is dropped.
    assert_eq!(ask(&mut client, "room:a", "add", 1), 2);
    // The service is told once.
    assert_eq!(ask(&mut client, "room:a", "unsent", 0), 1);
    assert_eq!(ask(&mut other, "room:a", "unsent", 0), 1);
    server.finish();
}

#[test]
fn answers_behind_one_that_never_fits_arrive() {
    let server = Server::start_program(&services(&["settings.max_events = 1000000"]));
    let mut client = connect(&server);
    let mut other = connect(&server);
    enter(&mut client, "room:a");
    enter(&mut other, "room:a");
    let mut batch = masked(TEXT, br#"["1","2","room:a","big",5000000]"#);
    let add = masked(TEXT, br#"["1","3","room:a","add",1]"#);
    batch.extend(add.repeat(5));
    client.get_mut().write_all(&batch).unwrap();
    // The service stays busy while those answers wait, and long after.
    let end = std::time::Instant::now() + std::time::Duration::from_millis(2500);
    while std::time::Instant::now() < end {
        ask(&mut other, "room:a", "mirror", 0);
        ask(&mut other, "room:a", "unsent", 0);
    }
    assert_eq!(ask(&mut other, "room:a", "unsent", 0), 1);
    for total in 1..=5 {
        let answer = format!(r#"["1",null,"room:a","total",{total}]"#);
        assert_eq!(hear(&mut client), answer);
    }
    server.finish();
}

#[test]
fn a_channel_is_told_that_its_message_was_dropped() {
    let source = SERVICES.replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    let mut client = connect(&server);
    enter(&mut client, "room:a");
    say(&mut client, r#"["1","2","room:a","busy",4000]"#);
    // The heap of a service holds 16 MiB, so not all of these.
    for _ in 0..17 {
        say(&mut client, r#"["1","3","room:a","huge",1000000]"#);
    }
    assert_eq!(hear(&mut client), r#"["1",null,"room:a","unsent",null]"#);
    // The channel and the service go on.
    assert_eq!(ask(&mut client, "room:a", "add", 3), 3);
    server.finish();
}

#[test]
fn a_channel_can_limit_its_kind() {
    let server = Server::start_program(SERVICES);
    let mut client = connect(&server);
    enter(&mut client, "room:a");
    enter(&mut client, "few:a");
    enter(&mut client, "few:b");
    let full =
        r#"["1","1","few:c","phx_reply",{"status":"error","response":{"reason":"too_many"}}]"#;
    say(&mut client, r#"["1","1","few:c","phx_join",{}]"#);
    assert_eq!(hear(&mut client), full);
    say(&mut client, r#"["1","2","few:a","phx_leave",{}]"#);
    assert_eq!(hear(&mut client), ok("1", "2", "few:a", "{}"));
    assert!(hear(&mut client).contains("phx_close"));
    enter(&mut client, "few:c");
    server.finish();
}

#[test]
fn the_heap_must_have_room_for_the_channels() {
    // 786432 + 4 * 65536 is 1048576.
    let cases = [
        ("16384", "0", "262144", "ok"),
        ("65536", "1", "1048577", "ok"),
        ("65536", "1", "1048576", "invalid"),
        ("65536", "4194304", "5242880", "ok"),
        ("65536", "4194304", "5242879", "invalid"),
        ("65536", "-1", "8388608", "invalid"),
        ("65536", "67108865", "67108864", "invalid"),
        ("9223372036854775807", "1", "67108864", "invalid"),
    ];
    let mut lines = Vec::new();
    for (queue, channels, heap, _) in cases {
        lines.push(format!("probe({queue}, {channels}, {heap})"));
    }
    let probe = r#"def probe(queue: i64, channels: i64, heap: i64) -> ():
    listener = std.net.listen(&std.net.loopback_v4(0u16), 128).unwrap()
    keys = std.actor.webapp.token.keys(b"0123456789abcdef0123456789abcdef").unwrap()
    mut settings = std.actor.webapp.config(keys, "socket").unwrap()
    settings.server.pending_output = queue
    settings.channel_heap = channels
    settings.server.heap_limit = heap
    stop = CancellationToken().unwrap()
    stop.cancel()
    match std.actor.webapp.serve_with_services(listener, Nothing, Chat(0), settings, &stop, Nothing):
        case Ok(_):
            print("ok").unwrap()
        case Err(ServerError.InvalidConfig):
            print("invalid").unwrap()
        case Err(_):
            print("other").unwrap()

def main() -> ():
"#;
    let start = SERVICES.split("def main() -> ():").next().unwrap();
    let source = format!("{start}{probe}    {}\n", lines.join("\n    "));
    let expected: Vec<_> = cases.iter().map(|case| case.3).collect();
    assert_eq!(support::run_file_stdout(&source), expected.join("\n"));
}

#[test]
fn every_channel_can_say_goodbye() {
    let server = Server::start_program(&services(&["settings.max_events = 1000000"]));
    let mut client = connect(&server);
    // More than max_tasks.
    for id in 0..70 {
        enter(&mut client, &format!("part:{id}"));
    }
    drop(client);
    let mut client = connect(&server);
    enter(&mut client, "room:a");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ask(&mut client, "room:a", "add", 0) != 70 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    server.finish();
}

#[test]
fn a_service_with_a_full_queue_can_start_a_timer() {
    let server = Server::start_program(&services(&["settings.max_events = 1000000"]));
    let mut client = connect(&server);
    enter(&mut client, "room:a");
    assert_eq!(ask(&mut client, "room:a", "add", 5), 5);
    say(&mut client, r#"["1","2","room:a","flood",1000]"#);
    assert_eq!(hear(&mut client), r#"[null,null,"room:a","tick",1000]"#);
    // It did not restart.
    assert_eq!(ask(&mut client, "room:a", "add", 0), 5);
    // Timers have a limit, and can be used again.
    for _ in 0..3 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while ask(&mut client, "room:a", "timers", 100) != 64 {
            assert!(std::time::Instant::now() < deadline);
            // Until the earlier ones have fired.
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    server.finish();
}

#[test]
fn a_service_waits_for_room_in_a_full_shard() {
    let source = services(&["settings.shards = 1", "settings.shard_topics = 3"])
        .replace("const crowded: bool = False", "const crowded: bool = True");
    let server = Server::start_program(&source);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut client = connect(&server);
    loop {
        assert!(std::time::Instant::now() < deadline);
        say(&mut client, r#"["1","1","room:a","phx_join",{}]"#);
        // The shard refuses this topic too, until the tally gives up two. The
        // mirror hears that it lacks what was published before it had room.
        if try_ask(&mut client, "room:a", "missed", 0) > Some(0) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(ask(&mut client, "room:a", "add", 4), 4);
    server.finish();
}

/// Has the client join `late:a` again and again while others publish more than
/// the mailbox of the only shard holds, until the channel is told that it
/// joined late. `before` is sent just before each join. The client must not
/// hear what its earlier channels broadcast for others.
fn join_late(server: &Server, client: &mut Client, before: &str) {
    const FILLS: usize = 20;
    let mut fillers: Vec<_> = (0..40).map(|_| connect(server)).collect();
    for filler in &mut fillers {
        enter(filler, "part:a");
    }
    let fill = masked(TEXT, br#"["1","2","part:a","fill",64]"#).repeat(FILLS);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    enter(client, "late:a");
    loop {
        assert!(std::time::Instant::now() < deadline, "never told");
        for filler in &mut fillers {
            filler.get_mut().write_all(&fill).unwrap();
        }
        let mut batch = Vec::new();
        for frame in [
            before,
            r#"["1","3","late:a","phx_leave",{}]"#,
            r#"["1","1","late:a","phx_join",{}]"#,
        ] {
            batch.extend(masked(TEXT, frame.as_bytes()));
        }
        client.get_mut().write_all(&batch).unwrap();
        for filler in &mut fillers {
            for _ in 0..FILLS {
                assert!(hear(filler).contains("phx_reply"));
            }
        }
        // Until the client hears the shard, which answers in order.
        let patience = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut is_late = false;
        let mut is_done = false;
        let mut frames = Vec::new();
        while !is_done {
            assert!(std::time::Instant::now() < patience, "heard {frames:?}");
            say(client, r#"["1","5","late:a","all",9]"#);
            say(client, r#"[null,"6","phoenix","heartbeat",{}]"#);
            loop {
                let frame = hear(client);

                assert!(!frame.contains("others"), "heard itself: {frame}");
                is_late |= frame.contains("missed");
                is_done |= frame.contains(r#""all",9"#);
                if frame.starts_with(r#"[null,"6""#) {
                    break;
                }
                frames.push(frame);
            }
        }
        if is_late {
            return;
        }
    }
}

fn one_shard() -> Server {
    let settings = ["settings.shards = 1", "settings.max_events = 1000000"];
    Server::start_program(&services(&settings))
}

#[test]
fn a_channel_that_joins_late_is_told_what_it_may_lack() {
    let server = one_shard();
    let mut client = connect(&server);
    join_late(&server, &mut client, r#"["1","2","late:a","fill",0]"#);
    server.finish();
}

#[test]
fn a_channel_that_rejoins_does_not_hear_itself() {
    let server = one_shard();
    let mut client = connect(&server);
    join_late(&server, &mut client, r#"["1","2","late:a","others",7]"#);
    server.finish();
}

/// What the others on `room:a` hear when a channel there ends. A lost
/// connection ends its channel some time later, so this can reach a client
/// that joined in the meantime, at any point after its join's reply.
const LEFT: &str = r#"[null,null,"room:a","left",null]"#;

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
                frame == LEFT || self.take(&frame),
                "{frame}, waiting for {expected:?}"
            );
        }
    }

    /// Asks for `event` and returns the reply to it, past presence frames and
    /// the last broadcasts of channels that ended. Any other frame fails, as
    /// does a reply that has not come in time.
    fn ask(&mut self, client: &mut Client, join: &str, event: &str, payload: &str) -> String {
        say(
            client,
            &format!(r#"["{join}","77","room:a","{event}",{payload}]"#),
        );
        let reply = format!(r#"["{join}","77","room:a","phx_reply","#);
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "no reply to {event:?} among other frames"
            );
            if let Err(error) = client.fill_buf() {
                panic!("no reply to {event:?}: {error}");
            }
            let frame = hear(client);
            if frame.starts_with(&reply) {
                return frame;
            }
            assert!(
                frame == LEFT || self.take(&frame),
                "{frame}, waiting for the reply to {event:?}"
            );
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
    let source = program(&[OPEN, GRACEFUL, "settings.shards = 3"])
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

/// The lines for the operator, once `enough` accepts them.
fn warned(server: &Server, wait: u64, enough: impl Fn(&[String]) -> bool) -> Vec<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait);
    loop {
        let lines: Vec<_> = server
            .errors()
            .split_inclusive('\n')
            .filter_map(|line| line.strip_prefix("webapp: ")?.strip_suffix('\n'))
            .map(str::to_owned)
            .collect();
        if enough(&lines) {
            return lines;
        }
        assert!(std::time::Instant::now() < deadline, "{lines:?}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Joins `room:a` and has its channel fail, `times` times.
fn fail(server: &Server, times: usize) {
    let mut client = connect(server);
    for _ in 0..times {
        join(&mut client, "1", "room:a");
        say(&mut client, r#"["1","3","room:a","fail",{}]"#);
        assert!(hear(&mut client).contains("last words"));
        assert!(hear(&mut client).contains("phx_error"));
    }
}

#[test]
fn the_operator_hears_of_failed_channels() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    say(&mut client, r#"["1","1","room:broken","phx_join",{}]"#);
    assert!(hear(&mut client).contains("join crashed"));
    // None of these is a failure.
    join(&mut client, "2", "room:a");
    say(&mut client, r#"["1","1","room:refused","phx_join",{}]"#);
    assert!(hear(&mut client).contains("not you"));
    say(&mut client, r#"["1","1","elsewhere","phx_join",{}]"#);
    assert!(hear(&mut client).contains("unmatched topic"));
    say(&mut client, r#"["2","3","room:a","fail",{}]"#);
    assert!(hear(&mut client).contains("last words"));
    let lines = warned(&server, 8, |lines| lines.len() >= 2);
    drop(client);
    server.finish();
    // No topic, identity or payload.
    let expected = [
        "Channel.join returned an error",
        "a channel ended with an error",
    ];
    assert_eq!(lines, expected);
}

#[test]
fn the_operator_hears_of_services_and_dropped_messages() {
    for workers in [0, 2] {
        let source = SERVICES.replace(
            "const workers: i64 = 0",
            &format!("const workers: i64 = {workers}"),
        );
        let server = Server::start_program(&source);
        let mut client = connect(&server);
        enter(&mut client, "room:a");
        say(&mut client, r#"["1","2","room:a","big",5000000]"#);
        let dropped = warned(&server, 8, |lines| !lines.is_empty());
        assert_eq!(dropped.len(), 1, "{dropped:?}");
        assert!(dropped[0].contains("tally"), "{dropped:?}");
        say(&mut client, r#"["1","2","room:a","fail",0]"#);
        let lines = warned(&server, 8, |lines| lines.len() >= 2);
        assert!(lines[1].contains("tally"), "{lines:?}");
        assert!(lines[1].contains("error"), "{lines:?}");
        drop(client);
        server.finish();
    }
}

#[test]
fn a_channel_can_write_a_line_for_the_operator() {
    let server = start(&[OPEN]);
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    say(&mut client, r#"["1","2","room:a","report",{}]"#);
    let lines = warned(&server, 8, |lines| !lines.is_empty());
    assert_eq!(lines, ["the channel says so"]);
    server.finish();
}

#[test]
fn a_service_that_cannot_be_made_is_reported() {
    let source = SERVICES.replace(
        "        Ok(Tally(name",
        "        if name == \"mirror\":\n            return Err(AllocError.OutOfMemory)\n        Ok(Tally(name",
    );
    assert_ne!(source, SERVICES);
    let server = Server::start_program(&source);
    let lines = warned(&server, 8, |lines| !lines.is_empty());
    assert!(
        lines
            .iter()
            .all(|line| line == "service mirror could not be made"),
        "{lines:?}"
    );
}

#[test]
fn lines_for_the_operator_are_limited_and_counted() {
    let server = start(&[OPEN]);
    fail(&server, 8);
    let failed = "a channel ended with an error";
    // The connection has ended, so its count needs no further line.
    let lines = warned(&server, 8, |lines| lines.len() >= 6);
    assert_eq!(lines[..5], [failed; 5]);
    assert_eq!(lines[5], "3 lines left out");
    assert_eq!(lines.len(), 6);
    // Fill the remaining 44 slots without hitting any connection's limit.
    for _ in 0..11 {
        fail(&server, 4);
    }
    // A queued warning can carry the count of later omissions. Wait for
    // all 50 lines to be written so we exercise the standalone count.
    let lines = warned(&server, 8, |lines| lines.len() >= 50);
    assert_eq!(lines[6..], [failed; 44]);
    for _ in 0..4 {
        fail(&server, 4);
    }
    let lines = warned(&server, 25, |lines| lines.len() >= 51);
    assert_eq!(lines.len(), 51, "{lines:?}");
    assert_eq!(lines[50], "16 lines left out");
    server.finish();
}

#[test]
fn lines_for_the_operator_can_be_turned_off() {
    let server = start(&[OPEN, "settings.warnings = False"]);
    fail(&server, 3);
    // The writer would have had time while these were served.
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    for id in 0..50 {
        beat(&mut client, &id.to_string());
    }
    let errors = server.errors();
    drop(client);
    server.finish();
    assert_eq!(errors, "");
}

/// The server serves and stops in good time although nobody can read what it
/// writes to standard error, which the shell sets up in `before`.
fn serve_unread(before: &str, stderr: Option<std::io::PipeWriter>) {
    let server = Server::start_command(&program(&[OPEN, GRACEFUL]), |executable, file| {
        let mut command = std::process::Command::new("sh");
        command
            .arg("-c")
            .arg(format!(
                "{before}exec \"$0\"{}",
                if stderr.is_none() { " 2</dev/null" } else { "" }
            ))
            .arg(executable);
        match stderr {
            Some(pipe) => command.stderr(pipe),
            None => command.stderr(file),
        };
        command
    });
    let start = std::time::Instant::now();
    for _ in 0..3 {
        fail(&server, 8);
    }
    let mut client = connect(&server);
    join(&mut client, "1", "room:a");
    // Long enough for the writer to try again.
    while start.elapsed().as_millis() < 1500 {
        let asked = std::time::Instant::now();
        beat(&mut client, "1");
        assert!(asked.elapsed().as_millis() < 3000);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    fail(&server, 1);
    drop(client);
    let stop = std::time::Instant::now();
    server.finish();
    assert!(stop.elapsed().as_millis() < 5000, "{:?}", stop.elapsed());
}

#[test]
fn a_full_standard_error_delays_nobody() {
    let (reader, writer) = std::io::pipe().unwrap();
    // dd fills the pipe without waiting. Its own description of the pipe is
    // nonblocking, not that of the server.
    let fill = "dd if=/dev/zero of=/proc/self/fd/3 bs=4096 oflag=nonblock 3>&2 2>/dev/null; ";
    serve_unread(fill, Some(writer));
    // It was full, and got no line.
    let mut held = Vec::new();
    let mut reader = reader;
    std::io::Read::read_to_end(&mut reader, &mut held).unwrap();
    assert!(held.len() >= 4096);
    assert!(held.iter().all(|byte| *byte == 0));
}

#[test]
fn a_closed_standard_error_delays_nobody() {
    // The other end is closed.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    serve_unread("", Some(writer));
    // Standard error is open for reading only.
    serve_unread("", None);
}

/// A socket with the identity that `path` hands out.
fn connect_as(server: &Server, path: &str) -> Client {
    connect_with(server, SOCKET, &auth(&page(server, path)))
}

/// Reads frames until one contains `part`.
fn hear_until(client: &mut Client, part: &str) {
    while !hear(client).contains(part) {}
}

/// Two sockets of ann and one of bob, in `topic`. `disconnect` is given bob's
/// and ends ann's. Each call needs a topic of its own: the clients of an
/// earlier one may still be leaving theirs.
fn log_out(server: &Server, topic: &str, disconnect: impl Fn(&mut Client)) {
    let mut bob = connect_as(server, "/token/bob");
    join(&mut bob, "1", topic);
    let mut anns: Vec<_> = (0..2)
        .map(|_| {
            let mut client = connect_as(server, "/token");
            join(&mut client, "1", topic);
            // Its subscriptions are in place.
            say(&mut client, &format!(r#"["1","2","{topic}","shout",0]"#));
            hear(&mut client);
            client
        })
        .collect();
    let start = std::time::Instant::now();
    disconnect(&mut bob);
    // Its channels end at once.
    for _ in 0..2 {
        hear_until(&mut bob, "left");
    }
    assert!(start.elapsed().as_millis() < 900);
    // Nothing is delivered or handled from then on.
    say(&mut bob, &format!(r#"["1","3","{topic}","shout",1]"#));
    for client in &mut anns {
        say(client, &format!(r#"["1","3","{topic}","shout",2]"#));
        say(client, &format!(r#"["1","4","{topic}","echo",1]"#));
    }
    for client in &mut anns {
        loop {
            let (_, opcode, _, payload) = read_frame(client);
            let text = String::from_utf8_lossy(&payload).into_owned();
            if opcode == CLOSE {
                assert_eq!(close_code(&payload), 4001);
                break;
            }
            // The other's first message, or its end if that came first.
            assert!(
                text == format!(r#"[null,null,"{topic}","shout",0]"#)
                    || text == format!(r#"[null,null,"{topic}","left",null]"#),
                "{text}"
            );
        }
        // The browser has had time to process a reply that clears a cookie.
        assert!(start.elapsed().as_millis() >= 950);
    }
    // phoenix.js connects again at once, now without the cookie.
    let mut again = connect(server);
    say(
        &mut again,
        &format!(r#"["1","1","{topic}","phx_join",{{}}]"#),
    );
    let refused = error("\"1\"", "1", topic, "unauthorized");
    assert_eq!(hear(&mut again), refused);
    // A cookie or token that is still valid opens a new socket.
    let mut again = connect_as(server, "/token");
    join(&mut again, "1", topic);
    hear_until(&mut bob, r#""shout",1"#);
    beat(&mut bob, "5");
    beat(&mut again, "5");
}

#[test]
fn a_disconnect_closes_every_socket_of_an_identity() {
    for workers in [0, 3] {
        let source = program(&["settings.shards = 2"]).replace(
            "const workers: i64 = 0",
            &format!("const workers: i64 = {workers}"),
        );
        let server = Server::start_program(&source);
        log_out(&server, "room:a", |_| {
            assert_eq!(page(&server, "/logout"), "bye")
        });
        log_out(&server, "room:b", |bob| {
            say(bob, r#"["1","2","room:b","disconnect","ann"]"#);
        });
        // A reply takes a limited number.
        assert_eq!(page(&server, "/logout/many"), "16");
        assert_eq!(counter(&server.finish(), "heaps"), 0);
    }
}

#[test]
fn a_client_can_disconnect_itself_and_an_identity_need_not_be_text() {
    let server = start(&[]);
    let mut ann = connect_as(&server, "/token");
    join(&mut ann, "1", "room:a");
    let mut client = connect_as(&server, "/token/bytes");
    join(&mut client, "1", "room:a");
    say(&mut client, r#"["1","2","room:a","disconnect bytes",0]"#);
    assert_eq!(hear_close(&mut client), 4001);
    hear_until(&mut ann, "left");
    beat(&mut ann, "2");
    server.finish();
}

#[test]
fn a_service_can_disconnect() {
    let server = Server::start_program(SERVICES);
    let mut other = connect(&server);
    enter(&mut other, "room:a");
    let mut ann = connect_as(&server, "/token");
    say(&mut other, r#"["1","2","room:a","out",0]"#);
    assert_eq!(hear_close(&mut ann), 4001);
    beat(&mut other, "3");
    let lines = warned(&server, 8, |lines| !lines.is_empty());
    assert_eq!(lines, ["somebody logged out"]);
    server.finish();
}

#[test]
fn a_client_cannot_name_the_topic_of_an_identity() {
    use sha2::Digest as _;
    let server = start(&[]);
    let mut ann = connect_as(&server, "/token");
    join(&mut ann, "1", "room:a");
    let mut topic = vec![0xff];
    topic.extend(sha2::Sha256::digest(b"ann"));
    // Its bytes, as JSON text that is not UTF-8 and in a binary message.
    let mut text = br#"["1","1",""#.to_vec();
    for byte in &topic {
        match byte {
            b'"' | b'\\' | 0..32 => text.extend(format!("\\u{byte:04x}").bytes()),
            _ => text.push(*byte),
        }
    }
    text.extend(br#"","phx_join",{}]"#);
    let mut binary = vec![0, 1, 1, topic.len() as u8, 4];
    binary.extend(b"11");
    binary.extend(&topic);
    binary.extend(b"echo");
    for (opcode, message) in [(TEXT, text), (2, binary)] {
        let mut bob = connect_as(&server, "/token/bob");
        bob.get_mut().write_all(&masked(opcode, &message)).unwrap();
        // 1007 for a text message that is not UTF-8.
        let code = hear_close(&mut bob);
        assert!(code == 1007 || code == 1008, "{code}");
    }
    // Its bytes as characters are another topic.
    let escaped: String = topic.iter().map(|byte| format!("\\u{byte:04x}")).collect();
    let mut bob = connect_as(&server, "/token/bob");
    join(&mut bob, "1", "room:b");
    say(
        &mut bob,
        &format!(r#"["2","2","{escaped}","phx_join",{{}}]"#),
    );
    assert!(hear(&mut bob).contains("unmatched topic"));
    say(
        &mut bob,
        &format!(r#"["1","3","room:b","publish","{escaped}"]"#),
    );
    beat(&mut bob, "4");
    beat(&mut ann, "4");
    std::thread::sleep(std::time::Duration::from_millis(1200));
    beat(&mut ann, "5");
    server.finish();
}

#[test]
fn a_disconnected_socket_ends_all_its_channels() {
    let server = start(&["settings.max_events = 1000000"]);
    let mut bob = connect_as(&server, "/token/bob");
    let mut ann = connect_as(&server, "/token");
    // More than max_tasks.
    for id in 0..70 {
        join(&mut bob, "1", &format!("room:{id}"));
        join(&mut ann, "1", &format!("room:{id}"));
    }
    page(&server, "/logout");
    let mut left = std::collections::BTreeSet::new();
    while left.len() < 70 {
        let frame = hear(&mut bob);
        assert!(frame.contains("left"), "{frame}");
        left.insert(frame);
    }
    assert_eq!(hear_close(&mut ann), 4001);
    server.finish();
}

#[test]
fn a_full_queue_refuses_a_disconnect() {
    let server = start(&["settings.max_tasks = 3"]);
    let mut client = connect_as(&server, "/token");
    join(&mut client, "1", "room:a");
    say(
        &mut client,
        r#"["1","2","room:a","disconnect until full",9]"#,
    );
    assert_eq!(hear(&mut client), ok("1", "2", "room:a", "3"));
    server.finish();
}

#[test]
fn a_socket_whose_identity_finds_no_room_is_closed() {
    let server = start(&["settings.shards = 1", "settings.shard_topics = 1"]);
    let mut ann = connect_as(&server, "/token");
    // The shard has its topic once a second socket of ann stays open.
    let mut other = connect_as(&server, "/token");
    beat(&mut other, "1");
    let mut bob = connect_as(&server, "/token/bob");
    assert_eq!(hear_close(&mut bob), 1013);
    warned(&server, 8, |lines| {
        lines
            .iter()
            .any(|line| line == "a socket closed: the shard of its identity is full")
    });
    beat(&mut ann, "2");
    server.finish();
}

/// Runs `act` while the only shard's mailbox is full most of the time. `act`
/// can set the flag to stop the flood for a while.
fn crowded(act: impl FnOnce(&Server, &std::sync::atomic::AtomicBool)) {
    let source = program(&[
        OPEN,
        "settings.shards = 1",
        "settings.max_events = 1000000",
        LONG_LEASE,
    ])
    .replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let calm = std::sync::atomic::AtomicBool::new(false);
    let fillers: Vec<_> = (0..40)
        .map(|_| {
            // Without an identity, and in a channel that survives a loss: a
            // shard this busy may fail to confirm subscriptions in time.
            let mut filler = connect(&server);
            join(&mut filler, "1", "room:tolerant");
            filler
        })
        .collect();
    std::thread::scope(|scope| {
        for mut filler in fillers {
            let (stop, calm) = (&stop, &calm);
            scope.spawn(move || {
                let fill = masked(TEXT, br#"["1","2","room:tolerant","fill",64]"#).repeat(20);
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if calm.load(std::sync::atomic::Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        continue;
                    }
                    filler.get_mut().write_all(&fill).unwrap();
                    let mut replies = 0;
                    while replies < 20 {
                        replies += usize::from(hear(&mut filler).contains("phx_reply"));
                    }
                }
            });
        }
        // A panic must stop them too.
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| act(&server, &calm)));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Err(cause) = ran {
            std::panic::resume_unwind(cause);
        }
    });
    server.finish();
}

const HALF_MINUTE: std::time::Duration = std::time::Duration::from_secs(30);

#[test]
fn an_operator_hears_of_a_disconnect_that_finds_no_room() {
    crowded(|server, _| {
        let mut client = connect(server);
        join(&mut client, "1", "room:tolerant");
        // The fillers' own lines, far more than the limit, do not crowd out
        // this one.
        let line = "webapp: a disconnect was dropped: no room";
        let start = std::time::Instant::now();
        while !server.errors().contains(line) {
            assert!(start.elapsed() < HALF_MINUTE, "{}", server.errors());
            // The channel hears of it too. Its own queue must not fill, as
            // that ends it.
            say(
                &mut client,
                r#"["1","2","room:tolerant","disconnect","nobody"]"#,
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        hear_until(&mut client, "unsent");
    });
}

/// The next close of a socket, for whatever reason.
fn hear_end(client: &mut Client) -> u16 {
    loop {
        let (_, opcode, _, payload) = read_frame(client);
        if opcode == CLOSE {
            return close_code(&payload);
        }
    }
}

#[test]
fn a_logout_is_answered_once_its_disconnect_is_on_its_way() {
    crowded(|server, _| {
        for _ in 0..40 {
            let mut ann = connect_as(server, "/token");
            // The connection closes after the reply.
            let reply = server.ask("/logout");
            if reply.status == 503 {
                continue;
            }
            assert_eq!(reply.status, 200);
            assert!(reply.header("set-cookie").is_some());
            // 1013 if its subscription had to wait for room as well.
            let code = hear_end(&mut ann);
            assert!(code == 4001 || code == 1013, "{code}");
        }
    });
}

/// The visitor keeps the cookie and can try again.
#[test]
fn a_logout_fails_if_its_disconnect_finds_no_room() {
    crowded(|server, _| {
        let start = std::time::Instant::now();
        let mut refused = 0;
        // Most find room within the second that they wait.
        while refused == 0 {
            assert!(start.elapsed() < 3 * HALF_MINUTE);
            let mut clients: Vec<_> = (0..60).map(|_| server.connect()).collect();
            for client in &mut clients {
                let request = "GET /logout HTTP/1.1\r\nHost: x\r\n\r\n";
                client.get_mut().write_all(request.as_bytes()).unwrap();
            }
            for client in &mut clients {
                let reply = response(client, false);
                if reply.status == 200 {
                    continue;
                }
                assert_eq!(reply.status, 503);
                assert_eq!(reply.header("set-cookie"), None);
                assert_eq!(reply.body, b"Service Unavailable\n");
                refused += 1;
            }
        }
        // No room for the disconnect, or none to ask whether it arrived.
        let lines = [
            "webapp: a reply's disconnect was lost: no room",
            "webapp: a reply's disconnect is uncertain: no room in its topic shard",
            "webapp: a reply's disconnect is uncertain: no answer from its topic shard",
        ];
        while !lines.iter().any(|line| server.errors().contains(line)) {
            assert!(start.elapsed() < 4 * HALF_MINUTE, "{}", server.errors());
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    });
}

/// Ann's channels are so slow that her mailbox stays full. A confirmed logout
/// is in it all the same, and a socket that could not take it is not
/// confirmed.
#[test]
fn a_logout_is_not_confirmed_while_a_socket_has_no_room_for_it() {
    let source = program(&[
        OPEN,
        "settings.shards = 1",
        "settings.mailbox = 8",
        "settings.max_events = 1000000",
    ])
    .replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    let late = "webapp: a reply's disconnect is late: no room in a socket's mailbox";
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut speaker = patient(connect(&server));
    join(&mut speaker, "1", "room:tolerant");
    let mut heard = BufReader::new(speaker.get_ref().try_clone().unwrap());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while heard.fill_buf().is_ok_and(|read| !read.is_empty()) {
                let size = heard.buffer().len();
                heard.consume(size);
            }
        });
        scope.spawn(|| {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                say(&mut speaker, r#"["1","2","room:tolerant","shout",0]"#);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            speaker
                .get_ref()
                .shutdown(std::net::Shutdown::Both)
                .unwrap();
        });
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let start = std::time::Instant::now();
            let mut confirmed = 0;
            while confirmed < 3 || !server.errors().contains(late) {
                assert!(start.elapsed() < 3 * HALF_MINUTE, "{}", server.errors());
                let mut ann = patient(connect_as(&server, "/token"));
                join(&mut ann, "1", "room:tolerant");
                let slow = masked(TEXT, br#"["1","2","room:tolerant","slow",0]"#);
                ann.get_mut().write_all(&slow.repeat(100)).unwrap();
                // Time for the mailbox to fill. If it does not, another ann
                // follows.
                std::thread::sleep(std::time::Duration::from_millis(100));
                loop {
                    let status = server.ask("/logout").status;
                    if status == 200 {
                        break;
                    }
                    assert_eq!(status, 503);
                }
                confirmed += 1;
                assert_eq!(hear_end(&mut ann), 4001);
            }
        }));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Err(cause) = ran {
            std::panic::resume_unwind(cause);
        }
    });
    server.finish();
}

/// A socket of ann that the shard knows, as her own message came back. While
/// what is left of a flood fills the shard, her socket or her channel may end
/// first.
fn known(server: &Server) -> Client {
    let start = std::time::Instant::now();
    loop {
        let mut ann = connect_as(server, "/token");
        ann.get_ref()
            .set_read_timeout(Some(std::time::Duration::from_millis(250)))
            .unwrap();
        for id in 0..8 {
            assert!(start.elapsed() < 2 * HALF_MINUTE, "{}", server.errors());
            let (event, payload) = if id == 0 {
                ("phx_join", "{}")
            } else {
                ("shout", "0")
            };
            say(
                &mut ann,
                &format!(r#"["1","{id}","room:a","{event}",{payload}]"#),
            );
            let mut ended = false;
            while !ended && ann.fill_buf().is_ok() {
                let (_, opcode, _, news) = read_frame(&mut ann);
                if String::from_utf8_lossy(&news).contains(r#""shout",0"#) {
                    return ann;
                }
                ended = opcode == CLOSE;
            }
            if ended {
                break;
            }
        }
    }
}

#[test]
fn a_disconnect_outlasts_the_client_that_asked_for_it() {
    crowded(|server, calm| {
        let lost = || server.errors().matches("disconnect was lost").count();
        for _ in 0..6 {
            // A slow machine may take minutes to subscribe her in the flood.
            calm.store(true, std::sync::atomic::Ordering::Relaxed);
            let mut ann = known(server);
            calm.store(false, std::sync::atomic::Ordering::Relaxed);
            // Time for the mailbox to fill.
            std::thread::sleep(std::time::Duration::from_millis(100));
            let before = lost();
            let mut client = server.connect();
            client
                .get_mut()
                .write_all(b"GET /logout HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap();
            // Resets the connection if the reply has arrived, else closes it.
            drop(client);
            // Without the line, the disconnect is in the shard's mailbox, and
            // ann closes as soon as it is handled, or as she would have to
            // trust the shard for too long.
            let start = std::time::Instant::now();
            loop {
                if ann.fill_buf().is_ok() {
                    if read_frame(&mut ann).1 == CLOSE {
                        break;
                    }
                } else if lost() > before {
                    break;
                }
                assert!(
                    start.elapsed() < DISTRUST + HALF_MINUTE,
                    "{}",
                    server.errors()
                );
            }
        }
    });
}

#[test]
fn a_reply_that_cannot_be_sent_still_disconnects() {
    let server = start(&[]);
    for request in [
        "GET /logout/broken HTTP/1.1\r\nHost: x\r\n\r\n",
        // Answered when its body has arrived.
        "POST /logout/broken HTTP/1.1\r\nHost: x\r\nOrigin: http://x\r\nContent-Length: 1\r\n\r\nx",
    ] {
        let mut ann = connect_as(&server, "/token");
        join(&mut ann, "1", "room:a");
        let mut client = server.connect();
        client.get_mut().write_all(request.as_bytes()).unwrap();
        assert_eq!(response(&mut client, false).status, 500, "{request}");
        assert_eq!(hear_close(&mut ann), 4001);
    }
    server.finish();
}

/// Metadata counts upwards while others come and go. A presence_state behind
/// a newer presence_diff, or a lost diff, would show an older count.
#[test]
fn presences_change_in_order_for_everyone_who_joins_meanwhile() {
    const TRACKERS: usize = 3;
    const LAST: i64 = 400;
    let source = program(&[OPEN, "settings.shards = 2", "settings.max_events = 1000000"])
        .replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    let enter = |client: &mut Client, id: usize| {
        say(
            client,
            &format!(r#"["{id}","{id}","room:a","phx_join",{{}}]"#),
        );
        hear_until(client, &format!(r#"["{id}","{id}","room:a","phx_reply""#));
        say(client, &format!(r#"["{id}","0","room:a","watch",0]"#));
    };
    // The count of each tracker that is shown.
    let counts = |here: &Here| -> BTreeMap<String, i64> {
        here.metas
            .iter()
            .map(|(key, metas)| {
                assert_eq!(metas.len(), 1, "{key}: {metas:?}");
                (key.clone(), metas[0]["n"].as_i64().unwrap())
            })
            .collect()
    };
    let trackers: Vec<_> = (0..TRACKERS).map(|_| connect(&server)).collect();
    let watchers: Vec<_> = (0..8).map(|_| connect(&server)).collect();
    std::thread::scope(|scope| {
        for (own, mut client) in trackers.into_iter().enumerate() {
            scope.spawn(move || {
                enter(&mut client, 1);
                for n in 0..=LAST {
                    say(
                        &mut client,
                        &format!(r#"["1","2","room:a","track",["t{own}",{{"n":{n}}}]]"#),
                    );
                    hear_until(&mut client, r#"["1","2","room:a","phx_reply""#);
                }
                // Its presence lasts until every watcher is done: the server
                // closes the socket.
                while read_frame(&mut client).1 != CLOSE {}
            });
        }
        let watching: Vec<_> = watchers
            .into_iter()
            .enumerate()
            .map(|(own, mut client)| {
                scope.spawn(move || {
                    // Half of them stay.
                    let rounds = if own % 2 == 0 { 1 } else { 30 };
                    for round in 1..=rounds {
                        enter(&mut client, round);
                        let mut here = Here::default();
                        let mut before = BTreeMap::new();
                        let mut frames = 0;
                        loop {
                            if !here.take(&hear(&mut client)) || !here.synced {
                                continue;
                            }
                            frames += 1;
                            let now = counts(&here);
                            for (key, count) in &before {
                                assert!(now[key] >= *count, "{before:?} then {now:?}");
                            }
                            let is_last = now.len() == TRACKERS && now.values().all(|n| *n == LAST);
                            before = now;
                            if is_last || (round < rounds && frames == 5) {
                                break;
                            }
                        }
                    }
                })
            })
            .collect();
        let results: Vec<_> = watching.into_iter().map(|thread| thread.join()).collect();
        let summary = server.finish();
        assert!(results.iter().all(Result::is_ok), "{summary}");
    });
}

/// Starts the channel fixture with its own copy of the framework, in which a
/// presence with the key "crash" traps the presence service, and a message to
/// `room:crash` the shard.
fn start_fragile(settings: &[&str], workers: usize) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let local = |source: &str| {
        let mut text = source.replace("std.actor.pubsub", "wa_pubsub");
        text = text.replace("std.actor.webapp.presence", "wa_presence");
        // The other modules stay those of std.
        let mut parts = text.split("std.actor.webapp");
        let mut made = parts.next().unwrap().to_owned();
        for part in parts {
            let name: String = part
                .chars()
                .skip(1)
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let is_module = part.starts_with('.')
                && [
                    "operator", "origin", "reply", "session", "site", "token", "wire",
                ]
                .contains(&name.as_str());
            made.push_str(if is_module { "std.actor.webapp" } else { "wa" });
            made.push_str(part);
        }
        made
    };
    let inject = |source: &str, place: &str, condition: &str| {
        assert_eq!(source.matches(place).count(), 1, "{place}");
        let indent = " ".repeat(place.len() - place.trim_start().len());
        source.replace(
            place,
            &format!("{indent}if {condition}:\n{indent}    fatal[()](\"injected\")\n{place}"),
        )
    };
    let presence = inject(
        include_str!("../stdlib/std/actor/webapp/presence.plenty"),
        "            size = cost(&item._name, &item._meta)\n",
        "same(&item.key, b\"crash\") and not item._renewal",
    );
    let pubsub = inject(
        include_str!("../stdlib/std/actor/pubsub.plenty"),
        "            return fan_out[P, W, M, E](known, wrap, &topic[:], &message, exclude, context)\n",
        "len(topic) == 10 and std.bytes.starts_with(&topic[:], b\"room:crash\")",
    )
    .replacen("from std.actor import", "import std.bytes\nfrom std.actor import", 1);
    let webapp = include_str!("../stdlib/std/actor/webapp.plenty");
    // Only std may trap by name.
    let fatal = "\ndef fatal[T](_why: &strview) -> T:\n    missing: Option[T] = Nothing\n    missing.unwrap()\n";
    for (name, text) in [
        ("wa_presence", &*presence),
        ("wa_pubsub", &*pubsub),
        ("wa", webapp),
    ] {
        let text = local(text).replace("__trap(", "fatal(") + fatal;
        std::fs::write(dir.path().join(format!("{name}.plenty")), text).unwrap();
    }
    let source = local(&program(settings)).replace(
        "const workers: i64 = 0",
        &format!("const workers: i64 = {workers}"),
    );
    Server::start_in(dir, &source, |executable, stderr| {
        let mut command = std::process::Command::new(executable);
        command.stderr(stderr);
        command
    })
}

/// Waits until `times` actors have trapped.
fn trapped(server: &Server, times: usize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while server.errors().matches("unwrap").count() < times {
        assert!(std::time::Instant::now() < deadline, "{}", server.errors());
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The presence service restarts, and the only one present on a topic leaves
/// before it has heard of them again.
#[test]
fn a_restarted_presence_service_corrects_a_topic_that_nobody_is_left_on() {
    for workers in [0, 3] {
        let server = start_fragile(
            &[
                OPEN,
                "mut rules = std.actor.webapp.presence.limits()",
                "rules.lease = std.time.seconds(9u32)",
                "settings.presence = Some(rules)",
            ],
            workers,
        );
        let mut watcher = connect(&server);
        join(&mut watcher, "1", "room:a");
        let mut seen = Here::default();
        seen.ask(&mut watcher, "1", "watch", "0");
        let mut ann = connect(&server);
        join(&mut ann, "1", "room:a");
        say(&mut ann, r#"["1","2","room:a","track",["ann",{}]]"#);
        seen.until(&mut watcher, "ann:{}");
        let mut other = connect(&server);
        join(&mut other, "1", "room:b");
        say(&mut other, r#"["1","2","room:b","track",["crash",{}]]"#);
        trapped(&server, 1);
        drop(ann);
        // The service listens for half a lease, then tells what it found.
        seen.until(&mut watcher, "");
        drop((watcher, other));
        server.finish();
    }
}

/// How long a socket with an identity may outlive its shard's last answer,
/// with its closing: no logout is confirmed for this long after a restart.
const DISTRUST: std::time::Duration = std::time::Duration::from_secs(21);

/// Waits for longer than any close may take.
fn patient(client: Client) -> Client {
    client
        .get_ref()
        .set_read_timeout(Some(DISTRUST + HALF_MINUTE))
        .unwrap();
    client
}

/// Fails the shard of `room:crash`, which a client joins for it. Returns the
/// time before that, and the client: its channel says "left" when it closes,
/// which would fail the shard again.
fn crash(server: &Server, times: usize) -> (std::time::Instant, Client) {
    let mut client = patient(connect(server));
    join(&mut client, "1", "room:crash");
    let before = std::time::Instant::now();
    say(&mut client, r#"["1","2","room:crash","shout",0]"#);
    trapped(server, times);
    (before, client)
}

/// A disconnect could have been lost with the shard, so sockets that one can
/// close connect again. Others only lose their channels.
#[test]
fn a_restarted_shard_closes_identified_sockets() {
    for workers in [0, 3] {
        let server = start_fragile(&[OPEN], workers);
        let mut known: Vec<_> = ["/token", "/token/bob"]
            .iter()
            .map(|path| patient(connect_as(&server, path)))
            .collect();
        for client in &mut known {
            join(client, "1", "room:a");
        }
        let mut anonymous = patient(connect(&server));
        join(&mut anonymous, "1", "room:a");
        join(&mut anonymous, "2", "room:crash");
        // The shard has all of them.
        for client in &mut known {
            say(client, r#"["1","2","room:a","shout",0]"#);
            hear_until(client, r#""shout",0"#);
        }
        say(&mut anonymous, r#"["2","3","room:crash","shout",0]"#);
        for client in &mut known {
            assert_eq!(hear_end(client), 1013);
        }
        // phoenix.js joins again after a phx_error.
        hear_until(&mut anonymous, "phx_error");
        let mut again = patient(connect_as(&server, "/token"));
        for client in [&mut again, &mut anonymous] {
            say(client, r#"["5","5","room:a","phx_join",{}]"#);
            hear_until(client, r#"["5",null,"room:a","welcome""#);
            say(client, r#"["5","6","room:a","shout",1]"#);
            hear_until(client, r#""shout",1"#);
        }
        // The new shard closes sockets for a disconnect at once, though it
        // cannot tell yet whether that is all of them.
        assert_eq!(server.ask("/logout").status, 503);
        assert_eq!(hear_end(&mut again), 4001);
        drop((known, again, anonymous));
        server.finish();
    }
}

/// The shard has forgotten ann's socket, and the socket has not yet noticed.
#[test]
fn a_logout_is_not_confirmed_while_a_failed_shard_may_have_forgotten_sockets() {
    for workers in [0, 3] {
        let server = start_fragile(&[OPEN], workers);
        // The first start is no restart.
        let mut ann = patient(connect_as(&server, "/token"));
        assert_eq!(server.ask("/logout").status, 200);
        assert_eq!(hear_end(&mut ann), 4001);
        let mut ann = patient(connect_as(&server, "/token"));
        join(&mut ann, "1", "room:a");
        let (mut failed, first) = crash(&server, 1);
        let mut culprits = vec![first];
        let reply = server.ask("/logout");
        assert_eq!(reply.status, 503);
        assert_eq!(reply.header("set-cookie"), None);
        // 4001 if it had subscribed again when the disconnect came.
        let code = hear_end(&mut ann);
        assert!(code == 1013 || code == 4001, "{code}");
        assert!(failed.elapsed() < DISTRUST + HALF_MINUTE);
        if workers > 0 {
            // A second failure starts the time again.
            let (again, second) = crash(&server, 2);
            failed = again;
            culprits.push(second);
        }
        while server.ask("/logout").status != 200 {
            assert!(failed.elapsed() < DISTRUST + HALF_MINUTE);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(failed.elapsed() >= DISTRUST, "{:?}", failed.elapsed());
        // Only the crashes that the test asked for.
        let errors = server.errors();
        assert_eq!(errors.matches("unwrap").count(), culprits.len(), "{errors}");
        drop(culprits);
        server.finish();
    }
}

/// The shard may fail before, between or after the disconnect and the question
/// about it. Whatever the answer, a confirmed logout leaves no socket.
#[test]
fn a_confirmed_logout_leaves_no_socket_when_its_shard_fails_at_that_moment() {
    let server = start_fragile(&[OPEN], 3);
    let mut anns: Vec<_> = (0..4)
        .map(|_| patient(connect_as(&server, "/token")))
        .collect();
    let mut trouble = patient(connect(&server));
    join(&mut trouble, "1", "room:crash");
    let mut clients: Vec<_> = (0..8).map(|_| server.connect()).collect();
    for (index, client) in clients.iter_mut().enumerate() {
        if index == 4 {
            say(&mut trouble, r#"["1","2","room:crash","shout",0]"#);
        }
        let request = b"GET /logout HTTP/1.1\r\nHost: x\r\n\r\n";
        client.get_mut().write_all(request).unwrap();
    }
    let mut confirmed = false;
    for client in &mut clients {
        let status = response(client, false).status;
        assert!(status == 200 || status == 503, "{status}");
        confirmed |= status == 200;
    }
    for ann in &mut anns {
        let code = hear_end(ann);
        // Confirmed by the shard that knew all of them.
        assert!(code == 4001 || (code == 1013 && !confirmed), "{code}");
    }
    trapped(&server, 1);
    server.finish();
}

/// `/logout` disconnects nobody, whose shard failed, and ann, whose shard did
/// not.
#[test]
fn a_logout_of_several_fails_if_one_shard_cannot_confirm() {
    let server = start_fragile(&[OPEN, "settings.shards = 2"], 3);
    let mut ann = patient(connect_as(&server, "/token"));
    join(&mut ann, "1", "room:a");
    let _culprit = crash(&server, 1);
    assert_eq!(server.ask("/logout").status, 503);
    assert_eq!(hear_end(&mut ann), 4001);
    let line = "webapp: a reply's disconnect is uncertain: its topic shard restarted lately";
    let start = std::time::Instant::now();
    while !server.errors().contains(line) {
        assert!(start.elapsed() < HALF_MINUTE, "{}", server.errors());
        // The question may have been lost with the shard's mailbox.
        assert_eq!(server.ask("/logout").status, 503);
    }
    server.finish();
}

#[test]
fn a_response_timeout_too_short_for_a_logout_is_refused() {
    let probe = r#"def probe(timeout: u32) -> ():
    listener = std.net.listen(&std.net.loopback_v4(0u16), 128).unwrap()
    mut settings = std.actor.webapp.config(std.actor.webapp.token.keys(secret).unwrap(), "socket").unwrap()
    settings.server.response_timeout = std.time.milliseconds(timeout)
    stop = CancellationToken().unwrap()
    stop.cancel()
    match std.actor.webapp.serve(listener, Nothing, Chat(std.actor.webapp.token.keys(secret).unwrap()), settings, &stop):
        case Ok(_):
            print("ok").unwrap()
        case Err(ServerError.InvalidConfig):
            print("invalid").unwrap()
        case Err(_):
            print("other").unwrap()

def main() -> ():
    probe(0u32)
    probe(1u32)
    probe(2999u32)
    probe(3000u32)
"#;
    let start = FIXTURE.split("def main() -> ():").next().unwrap();
    assert_eq!(
        support::run_file_stdout(&format!("{start}{probe}")),
        "ok\ninvalid\ninvalid\nok"
    );
}

#[test]
fn the_largest_limits_work_and_impossible_ones_are_refused() {
    const MAX: &str = "9223372036854775807";
    let rules = |topics, entries, topic_bytes, total| {
        format!(
            "settings.presence = Some(std.actor.webapp.presence.Limits({topics}, {entries}, {topic_bytes}, {total}, std.time.nanoseconds(u64.MAX)))"
        )
    };
    let server = start(&[
        OPEN,
        &rules(MAX, MAX, MAX, MAX),
        &format!("settings.max_message = Positive.try_from({MAX}).unwrap()"),
        &format!("settings.max_body = NonNegative.try_from({MAX}).unwrap()"),
        "settings.interval = std.time.nanoseconds(u64.MAX)",
        "settings.idle = std.time.seconds(86400u32)",
        "settings.max_events = 1000000000",
        "settings.max_topics = 1000000",
        "settings.max_subscriptions = 1000000",
        "settings.max_tasks = 1000000",
        "settings.max_tracks = 1000",
        "settings.shard_topics = 1000000",
        "settings.shard_subscriptions = 1000000",
    ]);
    attend(&server);
    server.finish();
    let mut lines = Vec::new();
    for zero in 0..5 {
        let mut limits = ["1"; 4];
        if zero < 4 {
            limits[zero] = "0";
        }
        lines.push(format!("probe({}, 86400)", limits.join(", ")));
    }
    lines.push("probe(1, 1, 1, 1, 86401)".to_owned());
    let probe = r#"def probe(topics: i64, entries: i64, topic_bytes: i64, total: i64, idle: i64) -> ():
    listener = std.net.listen(&std.net.loopback_v4(0u16), 128).unwrap()
    mut settings = std.actor.webapp.config(std.actor.webapp.token.keys(secret).unwrap(), "socket").unwrap()
    settings.presence = Some(std.actor.webapp.presence.Limits(topics, entries, topic_bytes, total, std.time.seconds(0u32)))
    settings.idle = std.time.seconds(u32(idle))
    stop = CancellationToken().unwrap()
    stop.cancel()
    match std.actor.webapp.serve(listener, Nothing, Chat(std.actor.webapp.token.keys(secret).unwrap()), settings, &stop):
        case Ok(_):
            print("ok").unwrap()
        case Err(ServerError.InvalidConfig):
            print("invalid").unwrap()
        case Err(_):
            print("other").unwrap()

def main() -> ():
"#;
    let start = FIXTURE.split("def main() -> ():").next().unwrap();
    let source = format!("{start}{probe}    {}\n", lines.join("\n    "));
    assert_eq!(
        support::run_file_stdout(&source),
        "invalid\ninvalid\ninvalid\ninvalid\nok\ninvalid"
    );
}
/// A client of `topic` that comes and goes, with what phoenix.js would show.
struct Visitor {
    client: Client,
    topic: &'static str,
    joined: usize,
    here: Here,
    /// Times that the channel was told of a loss.
    missed: usize,
}

impl Visitor {
    fn new(server: &Server, topic: &'static str) -> Self {
        let mut made = Self {
            client: connect(server),
            topic,
            joined: 0,
            here: Here::default(),
            missed: 0,
        };
        made.enter();
        made
    }

    fn send(&mut self, id: &str, event: &str, payload: &str) {
        let (join, topic) = (self.joined, self.topic);
        say(
            &mut self.client,
            &format!(r#"["{join}","{id}","{topic}","{event}",{payload}]"#),
        );
    }

    /// Also when it is there already.
    fn enter(&mut self) {
        self.joined += 1;
        let id = self.joined.to_string();
        self.send(&id, "phx_join", "{}");
        let reply = ok(&id, &id, self.topic, "{}");
        loop {
            let frame = hear(&mut self.client);
            if frame == reply {
                break;
            }
            self.missed += usize::from(frame.contains(r#""missed""#));
        }
        self.here = Here::default();
        self.send("0", "watch", "0");
    }

    fn read(&mut self) {
        let frame = hear(&mut self.client);
        assert!(!frame.contains("phx_error"), "{frame}");
        self.missed += usize::from(frame.contains(r#""missed""#));
        self.here.take(&frame);
    }

    /// Reads until exactly `expected` are shown.
    fn agree(&mut self, expected: &str) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !self.here.synced || self.here.shown() != expected {
            assert!(
                std::time::Instant::now() < deadline,
                "shows {:?} instead of {expected:?}",
                self.here.shown()
            );
            // Keeps frames coming, so that the deadline is noticed.
            self.send("9", "echo", "0");
            self.read();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Trouble {
    None,
    /// Broadcasts for which there is no room.
    Noise,
    /// The presence service traps in each round.
    Crash,
}

/// Everybody agrees on who is present whenever changes pause, though clients
/// join in the middle of them. A presence_state behind a newer
/// presence_diff, or a lost diff, leaves a client with a wrong list. Returns
/// the losses that channels were told of.
fn mingle(server: &Server, topic: &'static str, rounds: usize, trouble: Trouble) -> usize {
    const KEYS: [&str; 3] = ["k1", "k2", "k3"];
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let mut visitors: Vec<_> = (0..8).map(|_| Visitor::new(server, topic)).collect();
    // The first four show themselves.
    let mut truth = vec![BTreeMap::new(); 4];
    let mut other = connect(server);
    join(&mut other, "1", "room:other");
    for round in 0..rounds {
        for _ in 0..random(60) + 1 {
            let own = random(4) as usize;
            let key = KEYS[random(3) as usize];
            if random(10) < 6 {
                let n = random(3);
                visitors[own].send("8", "track", &format!(r#"["{key}",{{"n":{n}}}]"#));
                truth[own].insert(key, n);
            } else {
                visitors[own].send("8", "untrack", &format!("\"{key}\""));
                truth[own].remove(key);
            }
            if random(100) < 15 {
                visitors[4 + random(4) as usize].enter();
            }
            if random(100) < 4 {
                let own = random(4) as usize;
                visitors[own].enter();
                truth[own].clear();
            }
            if random(100) < 20 {
                std::thread::sleep(std::time::Duration::from_millis(random(20)));
            }
        }
        if trouble == Trouble::Noise {
            for visitor in &mut visitors {
                visitor.send("7", "flood", "20");
            }
        }
        if trouble == Trouble::Crash {
            say(&mut other, r#"["1","2","room:other","track",["crash",{}]]"#);
            trapped(server, round + 1);
        }
        let mut expected: Vec<_> = truth
            .iter()
            .flatten()
            .map(|(key, n)| format!(r#"{key}:{{"n":{n}}}"#))
            .collect();
        expected.sort();
        let expected = expected.join(" ");
        for visitor in &mut visitors {
            visitor.agree(&expected);
        }
    }
    visitors.iter().map(|visitor| visitor.missed).sum()
}

/// A lease whose renewals come too late to repair what a test looks for.
const LONG_LEASE: &str = "mut rules = std.actor.webapp.presence.limits()
    rules.lease = std.time.seconds(600u32)
    settings.presence = Some(rules)";

#[test]
fn everybody_agrees_on_who_is_present_whenever_changes_pause() {
    for workers in [0, 3] {
        let source = program(&[
            OPEN,
            "settings.shards = 2",
            "settings.max_events = 1000000",
            LONG_LEASE,
        ])
        .replace(
            "const workers: i64 = 0",
            &format!("const workers: i64 = {workers}"),
        );
        let server = Server::start_program(&source);
        mingle(&server, "room:a", 25, Trouble::None);
        server.finish();
    }
}

/// With mailboxes this small, broadcasts and answers to a watch are lost.
#[test]
fn everybody_agrees_on_who_is_present_after_losses() {
    let source = program(&[
        OPEN,
        "settings.mailbox = 2",
        "settings.max_events = 1000000",
        LONG_LEASE,
    ])
    .replace("const workers: i64 = 0", "const workers: i64 = 3");
    let server = Server::start_program(&source);
    assert!(mingle(&server, "room:tolerant", 10, Trouble::Noise) > 0);
    server.finish();
}

#[test]
fn everybody_agrees_on_who_is_present_after_the_service_restarts() {
    let server = start_fragile(
        &[
            OPEN,
            "mut rules = std.actor.webapp.presence.limits()",
            "rules.lease = std.time.seconds(4u32)",
            "settings.presence = Some(rules)",
            "settings.max_events = 1000000",
        ],
        3,
    );
    mingle(&server, "room:a", 5, Trouble::Crash);
    server.finish();
}

/// phoenix.js joins again a second after phx_error. This client does so at
/// once: it is told of a loss only after it has read what waited for it, so
/// that its own reading speed limits how often it starts again.
#[test]
fn a_client_that_is_always_too_slow_does_not_start_again_quickly() {
    let server = start(&[OPEN, "settings.max_events = 100000", PATIENT]);
    let mut slow = connect(&server);
    join(&mut slow, "1", "room:a");
    let mut healthy = connect(&server);
    join(&mut healthy, "1", "room:a");
    let joins = std::sync::atomic::AtomicUsize::new(1);
    let sent = std::sync::atomic::AtomicUsize::new(0);
    const ENOUGH: usize = 4;
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            // Bytes that it read since it joined.
            let (mut read, mut least) = (0, usize::MAX);
            let mut frames = 0;
            while joins.load(std::sync::atomic::Ordering::Relaxed) < ENOUGH {
                let frame = hear(&mut slow);
                if frame.contains("phx_error") {
                    least = least.min(read);
                    read = 0;
                    let next = joins.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    join(&mut slow, &next.to_string(), "room:a");
                }
                read += frame.len();
                frames += 1;
                // At a third of the speed at which they are sent.
                while sent.load(std::sync::atomic::Ordering::Relaxed) < 3 * frames
                    && joins.load(std::sync::atomic::Ordering::Relaxed) < ENOUGH
                {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
            least
        });
        let text = "x".repeat(60000);
        let start = std::time::Instant::now();
        let mut longest = std::time::Duration::ZERO;
        while joins.load(std::sync::atomic::Ordering::Relaxed) < ENOUGH {
            assert!(start.elapsed() < 2 * HALF_MINUTE, "it is not slow");
            let asked = std::time::Instant::now();
            say(
                &mut healthy,
                &format!(r#"["1","2","room:a","shout","{text}"]"#),
            );
            assert!(hear(&mut healthy).contains("shout"));
            longest = longest.max(asked.elapsed());
            sent.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let least = reader.join().unwrap();
        // Half of what may wait in the server.
        assert!(least > 131072, "only {least} bytes");
        assert!(
            longest.as_secs() < 2,
            "the healthy client waited {longest:?}"
        );
    });
    drop((slow, healthy));
    server.finish();
}

#[test]
fn a_presence_watcher_that_falls_behind_catches_up() {
    let server = start(&[OPEN, "settings.max_events = 100000", PATIENT]);
    let text = "x".repeat(60000);
    for topic in ["room:tolerant", "room:a"] {
        let mut slow = Visitor::new(&server, topic);
        let mut busy = Visitor::new(&server, topic);
        for n in 0..400 {
            busy.send("2", "track", &format!(r#"["k1",{{"n":{n}}}]"#));
            let change = if n % 2 == 0 { "track" } else { "untrack" };
            let payload = if n % 2 == 0 {
                r#"["k2",{"n":0}]"#
            } else {
                r#""k2""#
            };
            busy.send("3", change, payload);
            busy.send("4", "shout", &format!("\"{n}-{text}\""));
            let start = format!(r#"[null,null,"{topic}","shout","{n}-"#);
            loop {
                let frame = hear(&mut busy.client);
                if frame.starts_with(&start) {
                    break;
                }
                busy.here.take(&frame);
            }
        }
        busy.agree(r#"k1:{"n":399}"#);
        loop {
            let frame = hear(&mut slow.client);
            if frame.contains(r#""missed""#) {
                break;
            }
            if frame.contains("phx_error") {
                slow.enter();
                break;
            }
            assert!(!frame.contains(r#""shout","399-"#), "it lost nothing");
            slow.here.take(&frame);
        }
        slow.agree(r#"k1:{"n":399}"#);
    }
    server.finish();
}

/// The presence service finds no room for some of its broadcasts then, and
/// nobody else knows of these losses.
#[test]
fn everybody_agrees_on_who_is_present_while_a_shard_is_overloaded() {
    crowded(|server, _| {
        mingle(server, "room:tolerant", 10, Trouble::None);
    });
}

const POOL: &str = include_str!("fixtures/actor_webapp/pool.plenty");

/// A server whose service and pages use one pool with one worker, with a
/// directory for its files. Three jobs at most for the service.
struct Pooled {
    server: Server,
    dir: tempfile::TempDir,
}

impl Pooled {
    fn start(workers: usize, changes: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("page"), "from a file").unwrap();
        let name = |file: &str| dir.path().join(file).to_str().unwrap().to_owned();
        let mut source = POOL
            .replace(
                "const workers: i64 = 0",
                &format!("const workers: i64 = {workers}"),
            )
            .replace("\"RELEASE\"", &format!("\"{}\"", name("release")))
            .replace("\"BEGUN\"", &format!("\"{}\"", name("begun")))
            .replace("\"PAGE\"", &format!("\"{}\"", name("page")));
        source = source.replace("FIXTURES", &support::tls_fixtures());
        for (old, new) in changes {
            assert!(source.contains(old), "{old}");
            source = source.replace(old, new);
        }
        let server = Server::start_program(&source);
        Self { server, dir }
    }

    /// Has the service start a job that ignores its cancellation.
    fn outlive(&self, client: &mut Client) {
        assert_eq!(told(client, "outlive", 0), "started");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !self.dir.path().join("begun").exists() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Lets the job that ignores its cancellation end.
    fn release(&self) {
        std::fs::write(self.dir.path().join("release"), "").unwrap();
    }

    fn read(&self, client: &mut Client, id: u32, file: &str) {
        let name = self.dir.path().join(file);
        let name = name.to_str().unwrap();
        say(client, &format!(r#"["1","{id}","room:a","read","{name}"]"#));
    }

    /// Every job has ended and nothing is left of the server.
    fn finish(self) {
        let summary = self.server.finish();
        assert!(summary.contains("idle True"), "{summary}");
    }
}

/// What the files service says to `event`.
fn told(client: &mut Client, event: &str, n: i64) -> String {
    say(client, &format!(r#"["1","9","room:a","{event}",{n}]"#));
    let frame = hear(client);
    let text = frame.strip_prefix(r#"["1",null,"room:a","said",""#);
    let text = text.unwrap_or_else(|| panic!("{frame}"));
    text.strip_suffix(r#""]"#).unwrap().to_owned()
}

/// Tries until the service can start `n` jobs at once.
fn hang_in_time(client: &mut Client, n: i64) {
    let expected = format!("{n} all");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let text = told(client, "hang", n);
        if text == expected {
            return;
        }
        assert_eq!(told(client, "abandon", 0), "abandoned");
        assert!(std::time::Instant::now() < deadline, "{text}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn a_service_and_a_page_answer_with_what_a_job_read() {
    for workers in [0, 3] {
        let pooled = Pooled::start(workers, &[]);
        let mut first = connect(&pooled.server);
        let mut second = connect(&pooled.server);
        enter(&mut first, "room:a");
        enter(&mut second, "room:a");
        for id in 2..30 {
            pooled.read(&mut first, id, "page");
            pooled.read(&mut second, id, "missing");
            let id = id.to_string();
            assert_eq!(hear(&mut first), ok("1", &id, "room:a", "\"from a file\""));
            let refused = error("\"1\"", &id, "room:a", "not found");
            assert_eq!(hear(&mut second), refused);
            assert_eq!(page(&pooled.server, "/file"), "from a file");
        }
        assert_eq!(told(&mut first, "strays", 0), "0");
        drop((first, second));
        pooled.finish();
    }
}

#[test]
fn a_service_has_a_limited_number_of_jobs() {
    let pooled = Pooled::start(0, &[]);
    let mut client = connect(&pooled.server);
    enter(&mut client, "room:a");
    assert_eq!(told(&mut client, "hang", 5), "3 full");
    // The service goes on while they run.
    assert_eq!(told(&mut client, "strays", 0), "0");
    assert_eq!(told(&mut client, "hang", 1), "0 full");
    assert_eq!(told(&mut client, "abandon", 0), "abandoned");
    assert_eq!(told(&mut client, "hang", 5), "3 full");
    assert_eq!(told(&mut client, "abandon", 0), "abandoned");
    // Jobs whose handle is gone count until their deadline.
    assert_eq!(told(&mut client, "lose", 5), "3 full");
    hang_in_time(&mut client, 3);
    // None of these has given a result.
    assert_eq!(told(&mut client, "strays", 0), "0");
    drop(client);
    pooled.finish();
}

#[test]
fn a_full_pool_refuses_a_job() {
    let pooled = Pooled::start(0, &[("NativeLimits(1, 8,", "NativeLimits(1, 2,")]);
    let mut client = connect(&pooled.server);
    enter(&mut client, "room:a");
    assert_eq!(told(&mut client, "hang", 5), "2 full");
    assert_eq!(told(&mut client, "abandon", 0), "abandoned");
    hang_in_time(&mut client, 2);
    drop(client);
    pooled.finish();
}

#[test]
fn a_job_needs_a_pool_of_its_kind() {
    let pooled = Pooled::start(0, &[]);
    let mut client = connect(&pooled.server);
    enter(&mut client, "room:a");
    // More than the limit: a refused job takes no place.
    for _ in 0..5 {
        assert_eq!(told(&mut client, "wrong", 0), "invalid");
    }
    assert_eq!(told(&mut client, "hang", 3), "3 all");
    drop(client);
    pooled.finish();

    let without = Pooled::start(0, &[("pooled: bool = True", "pooled: bool = False")]);
    let mut client = connect(&without.server);
    enter(&mut client, "room:a");
    assert_eq!(told(&mut client, "hang", 1), "0 invalid");
    assert_eq!(told(&mut client, "wrong", 0), "invalid");
    without.read(&mut client, 2, "page");
    let refused = error("\"1\"", "2", "room:a", "not found");
    assert_eq!(hear(&mut client), refused);
    assert_eq!(page(&without.server, "/file"), "no pool");
    drop(client);
    without.finish();
}

#[test]
fn a_restarted_service_hears_of_no_earlier_job() {
    for workers in [0, 2] {
        let pooled = Pooled::start(workers, &[]);
        let mut client = connect(&pooled.server);
        enter(&mut client, "room:a");
        pooled.outlive(&mut client);
        assert_eq!(told(&mut client, "hang", 5), "2 full");
        say(&mut client, r#"["1","2","room:a","fail",0]"#);
        // The application's only worker is busy; the operator still hears.
        let lines = warned(&pooled.server, 8, |lines| !lines.is_empty());
        assert!(lines[0].contains("files"), "{lines:?}");
        // The new service has all its places, and the old jobs run no longer
        // once the first gives up the worker.
        assert_eq!(told(&mut client, "hang", 5), "3 full");
        assert_eq!(told(&mut client, "abandon", 0), "abandoned");
        pooled.release();
        pooled.read(&mut client, 3, "page");
        let found = ok("1", "3", "room:a", "\"from a file\"");
        assert_eq!(hear(&mut client), found);
        assert_eq!(told(&mut client, "strays", 0), "0");
        drop(client);
        pooled.finish();
    }
}

#[test]
fn a_client_that_leaves_gets_no_answer_from_its_job() {
    let pooled = Pooled::start(0, &[]);
    let mut client = connect(&pooled.server);
    let mut other = connect(&pooled.server);
    enter(&mut client, "room:a");
    enter(&mut other, "room:a");
    pooled.outlive(&mut other);
    pooled.read(&mut client, 2, "page");
    // The service has the request once it answers this.
    assert_eq!(told(&mut client, "strays", 0), "0");
    say(&mut client, r#"["1","3","room:a","phx_leave",{}]"#);
    assert_eq!(hear(&mut client), ok("1", "3", "room:a", "{}"));
    assert_eq!(hear(&mut client), r#"["1","1","room:a","phx_close",{}]"#);
    enter(&mut client, "room:a");
    pooled.release();
    pooled.read(&mut other, 4, "page");
    let found = ok("1", "4", "room:a", "\"from a file\"");
    assert_eq!(hear(&mut other), found);
    beat(&mut client, "5");
    drop((client, other));
    pooled.finish();
}

#[test]
fn stopping_waits_for_a_job_that_ignores_its_cancellation() {
    let pooled = Pooled::start(0, &[]);
    let mut client = connect(&pooled.server);
    enter(&mut client, "room:a");
    pooled.outlive(&mut client);
    drop(client);
    std::thread::scope(|scope| {
        let dir = pooled.dir.path().to_owned();
        let stopped = scope.spawn(move || pooled.finish());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!stopped.is_finished());
        std::fs::write(dir.join("release"), "").unwrap();
        stopped.join().unwrap();
    });
}

/// A client side of TLS in front of a server, which then has the tunnel's
/// port: every test of plain sockets works over TLS.
struct Tunnel(std::process::Child);

impl Tunnel {
    fn open(server: &mut Server) -> Self {
        let mut child = std::process::Command::new("python3")
            .args(["-c", include_str!("fixtures/actor_webapp/tunnel.py")])
            .arg(server.port.to_string())
            .arg(format!("{}/ca.pem", support::tls_fixtures()))
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut port = String::new();
        let output = child.stdout.take().unwrap();
        std::io::BufRead::read_line(&mut BufReader::new(output), &mut port).unwrap();
        let tunnel = Self(child);
        server.port = port.trim().parse().unwrap();
        tunnel
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The program with TLS and this many workers.
fn secured(source: &str, workers: usize) -> String {
    let source = source.replace("FIXTURES", &support::tls_fixtures());
    let changed = source
        .replace("const secure: bool = False", "const secure: bool = True")
        .replace(
            "const workers: i64 = 0",
            &format!("const workers: i64 = {workers}"),
        );
    assert_ne!(changed, source);
    changed
}

#[test]
fn channels_talk_over_tls() {
    for workers in [0, 3] {
        let source = secured(&program(&[OPEN, GRACEFUL, "settings.shards = 2"]), workers);
        let mut server = Server::start_program(&source);
        let tunnel = Tunnel::open(&mut server);
        talk(&server);
        attend(&server);
        // More than one TLS record.
        let mut client = connect(&server);
        join(&mut client, "1", "room:large");
        let text = "x".repeat(60000);
        for _ in 0..20 {
            say(
                &mut client,
                &format!(r#"["1","2","room:large","shout","{text}"]"#),
            );
            assert!(hear(&mut client).contains(&text));
        }
        // A trap ends one socket; stopping ends the others in good order.
        let mut other = connect(&server);
        join(&mut other, "1", "room:trap");
        say(&mut other, r#"["1","2","room:trap","trap",{}]"#);
        closed(&mut other);
        beat(&mut client, "3");
        let reader = std::thread::spawn(move || hear_close(&mut client));
        server.finish();
        assert_eq!(reader.join().unwrap(), 1001);
        drop(tunnel);
    }
}

#[test]
fn a_slow_client_over_tls_loses_its_channel_alone() {
    let source = secured(
        &program(&[OPEN, "settings.max_events = 100000", PATIENT]),
        0,
    );
    let mut server = Server::start_program(&source);
    let _tunnel = Tunnel::open(&mut server);
    let (slow, healthy, _) = overwhelm(&server, "room:a");
    drop((slow, healthy));
    server.finish();
}

#[test]
fn services_work_over_tls() {
    for workers in [0, 3] {
        let mut server = Server::start_program(&secured(SERVICES, workers));
        let _tunnel = Tunnel::open(&mut server);
        use_services(&server);
        server.finish();
    }
}

#[test]
fn hosts_and_jobs_work_over_tls() {
    for workers in [0, 3] {
        let secure = [("const secure: bool = False", "const secure: bool = True")];
        let mut pooled = Pooled::start(workers, &secure);
        let _tunnel = Tunnel::open(&mut pooled.server);
        let mut client = connect(&pooled.server);
        enter(&mut client, "room:a");
        for id in 2..10 {
            pooled.read(&mut client, id, "page");
            let found = ok("1", &id.to_string(), "room:a", "\"from a file\"");
            assert_eq!(hear(&mut client), found);
            assert_eq!(page(&pooled.server, "/file"), "from a file");
        }
        drop(client);
        pooled.finish();
    }
}

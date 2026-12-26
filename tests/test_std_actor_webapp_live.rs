//! `std.actor.webapp.live`: the first render and its token, then pages over
//! real sockets as phoenix.js drives them.
use super::test_std_actor_http_server::{Reply, Server, closed, response};
use super::test_std_http_websocket::{KEY, masked, read_frame, upgrade};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

fn passes(name: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/actor_webapp")
        .join(name);
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("program");
    plenty::compile_file_to_executable_with_options(
        &path,
        &executable,
        None,
        &plenty::CompileOptions::default(),
    )
    .unwrap_or_else(|error| panic!("{name}\n{error}"));
    let output = std::process::Command::new(executable).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"ok\n");
}

#[test]
fn the_first_render_signs_its_page_and_refuses_bad_input() {
    passes("live_render.plenty");
}

#[cfg(target_os = "linux")]
#[test]
fn copies_for_connections_do_not_keep_templates_again() {
    passes("live_copies.plenty");
}

const SITE: &str = include_str!("fixtures/actor_webapp/live.plenty");
const TEXT: u8 = 1;

fn start(pages: &str) -> Server {
    Server::start_program(&SITE.replace("# PAGES", pages))
}

fn get(server: &Server, path: &str, cookie: &str) -> Reply {
    let mut client = server.connect();
    let cookie = match cookie {
        "" => String::new(),
        value => format!("Cookie: {value}\r\n"),
    };
    write!(
        client.get_mut(),
        "GET {path} HTTP/1.1\r\nHost: x\r\n{cookie}Connection: close\r\n\r\n"
    )
    .unwrap();
    response(&mut client, false)
}

fn start_with(settings: &str) -> Server {
    Server::start_program(&SITE.replace("# SETTINGS", settings))
}

/// What live.js reads from the document at `path`.
struct Page {
    topic: String,
    token: String,
    html: String,
}

fn page(server: &Server, path: &str, cookie: &str) -> Page {
    let reply = get(server, path, cookie);
    let html = String::from_utf8(reply.body).unwrap();
    assert_eq!(reply.status, 200, "{html}");
    let attribute = |name: &str| {
        let rest = html.split_once(&format!("{name}=\"")).unwrap().1;
        rest.split_once('"').unwrap().0.to_owned()
    };
    Page {
        topic: format!("lv:{}", attribute("data-live")),
        token: attribute("data-session"),
        html,
    }
}

/// The cookie that `path` sets, as a browser returns it.
fn cookie(server: &Server, path: &str) -> String {
    let reply = get(server, path, "");
    let value = reply.header("set-cookie").unwrap();
    value.split(';').next().unwrap().to_owned()
}

struct Socket {
    client: BufReader<TcpStream>,
    refs: u32,
    joins: HashMap<String, String>,
}

impl Socket {
    fn open(server: &Server, cookie: &str) -> Self {
        let mut client = server.connect();
        let mut extra = "Origin: http://127.0.0.1\r\n".to_owned();
        if !cookie.is_empty() {
            extra += &format!("Cookie: {cookie}\r\n");
        }
        client
            .get_mut()
            .write_all(upgrade("/socket/websocket?vsn=2.0.0", KEY, &extra).as_bytes())
            .unwrap();
        // A 101 has no body, as an answer to HEAD has none.
        assert_eq!(response(&mut client, true).status, 101);
        Self {
            client,
            refs: 0,
            joins: HashMap::new(),
        }
    }

    fn say(&mut self, topic: &str, event: &str, payload: &Value) -> String {
        self.refs += 1;
        let reference = self.refs.to_string();
        if event == "phx_join" {
            self.joins.insert(topic.to_owned(), reference.clone());
        }
        let frame = json!([self.joins[topic], reference, topic, event, payload]).to_string();
        self.client
            .get_mut()
            .write_all(&masked(TEXT, frame.as_bytes()))
            .unwrap();
        reference
    }

    /// The next frame: its topic, event, reference and payload.
    fn hear(&mut self) -> (String, String, Value, Value) {
        let (_, opcode, _, payload) = read_frame(&mut self.client);
        assert_eq!(opcode, TEXT, "{payload:?}");
        let mut frame: Vec<Value> = serde_json::from_slice(&payload).unwrap();
        let payload = frame.pop().unwrap();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        (text(&frame[2]), text(&frame[3]), frame[1].take(), payload)
    }

    /// The status and response of the reply that comes next.
    fn reply(&mut self, reference: &str) -> (String, Value) {
        let (_, event, answered, mut payload) = self.hear();
        assert_eq!(event, "phx_reply", "{payload}");
        assert_eq!(answered, reference);
        let status = payload["status"].as_str().unwrap().to_owned();
        (status, payload["response"].take())
    }

    fn join(&mut self, topic: &str, token: &str) -> (String, Value) {
        let payload = json!({"session": token, "url": "/anything"});
        let reference = self.say(topic, "phx_join", &payload);
        self.reply(&reference)
    }

    /// Joins and returns the rendered tree.
    fn joined(&mut self, page: &Page) -> Value {
        let (status, mut response) = self.join(&page.topic, &page.token);
        assert_eq!(status, "ok", "{response}");
        response["rendered"].take()
    }

    fn send(&mut self, page: &Page, name: &str) -> String {
        let payload = json!({"type": "click", "event": name, "value": {}});
        self.say(&page.topic, "event", &payload)
    }

    /// An event whose reply must be `response`.
    fn click(&mut self, page: &Page, name: &str, response: Value) {
        let reference = self.send(page, name);
        assert_eq!(self.reply(&reference), ("ok".to_owned(), response));
    }

    /// The payload of the push that comes next.
    fn push(&mut self, page: &Page, name: &str) -> Value {
        let (topic, event, _, payload) = self.hear();
        assert_eq!((&*topic, &*event), (&*page.topic, name), "{payload}");
        payload
    }
}

fn count(value: i64) -> Value {
    json!({"diff": {"p": {"0": value.to_string()}}})
}

fn refused(reason: &str) -> (String, Value) {
    ("error".to_owned(), json!({ "reason": reason }))
}

/// Stops the server, which must have freed every actor.
fn ends_cleanly(server: Server, traps: u32) {
    let summary = server.finish();
    assert!(summary.contains(&format!("trapped {traps}")), "{summary}");
    assert!(summary.contains("heaps 0"), "{summary}");
}

#[test]
fn an_event_returns_only_what_changed() {
    let server = start("");
    let page = page(&server, "/", "");
    assert!(page.html.contains("<b>0</b><ul></ul>"), "{}", page.html);
    let mut socket = Socket::open(&server, "");
    assert_eq!(
        socket.joined(&page),
        json!({"s": ["<b>", "</b><ul>", "</ul>"], "d": ["0", {"s": ["<li>", "</li>"], "e": []}]})
    );
    socket.click(&page, "add", count(1));
    socket.click(&page, "nothing", json!({}));
    let payload = json!({"type": "submit", "event": "note", "value": {"text": "<script>&é"}});
    let reference = socket.say(&page.topic, "event", &payload);
    let change = json!({"n": 1, "a": [["&lt;script&gt;&amp;é"]]});
    let (status, response) = socket.reply(&reference);
    assert_eq!(status, "ok");
    assert_eq!(response, json!({"diff": {"p": {"1": change}}}));
    ends_cleanly(server, 0);
}

#[test]
fn a_reconnected_page_starts_again_from_its_session() {
    let server = start("");
    let page = page(&server, "/", "");
    for _ in 0..2 {
        let mut socket = Socket::open(&server, "");
        assert_eq!(socket.joined(&page)["d"][0], "0");
        socket.click(&page, "add", count(1));
        // Joining again on the same socket replaces the page.
        let payload = json!({"session": page.token});
        let reference = socket.say(&page.topic, "phx_join", &payload);
        let (mut event, mut answered, mut payload) = (String::new(), json!(null), json!(null));
        while event != "phx_reply" {
            (_, event, answered, payload) = socket.hear();
        }
        assert_eq!(answered, reference.as_str());
        assert_eq!(payload["response"]["rendered"]["d"][0], "0", "{payload}");
        socket.click(&page, "add", count(1));
    }
    ends_cleanly(server, 0);
}

#[test]
fn a_page_joins_only_with_its_own_fresh_token() {
    let server = start("");
    let good = page(&server, "/", "");
    let other = page(&server, "/", "");
    let old = page(&server, "/old", "");
    let mut socket = Socket::open(&server, "");
    assert_eq!(socket.join(&old.topic, &old.token), refused("expired"));
    let mut forged = good.token.clone().into_bytes();
    let middle = forged.len() / 2;
    forged[middle] = if forged[middle] == b'A' { b'B' } else { b'A' };
    let forged = String::from_utf8(forged).unwrap();
    for token in [other.token.as_str(), &forged, "", "x"] {
        let answer = socket.join(&good.topic, token);
        assert_eq!(answer, refused("unauthorized"), "{token}");
    }
    for payload in [json!({}), json!([]), json!({"session": 1}), json!(null)] {
        let reference = socket.say(&good.topic, "phx_join", &payload);
        let answer = socket.reply(&reference);
        assert_eq!(answer, refused("unauthorized"), "{payload}");
    }
    for topic in ["lv:", "lv:missing-1", "room:1"] {
        assert_eq!(socket.join(topic, &good.token).0, "error", "{topic}");
    }
    socket.joined(&good);
    ends_cleanly(server, 0);
}

#[test]
fn a_users_page_joins_only_on_that_users_socket() {
    let server = start("");
    let ann = cookie(&server, "/login?ann");
    let bob = cookie(&server, "/login?bob");
    let expired = cookie(&server, "/expired?ann");
    let page = page(&server, "/", &ann);
    for wrong in ["", &bob, &expired, "site=forged"] {
        let mut socket = Socket::open(&server, wrong);
        let answer = socket.join(&page.topic, &page.token);
        assert_eq!(answer, refused("unauthorized"), "{wrong}");
    }
    Socket::open(&server, &ann).joined(&page);
    ends_cleanly(server, 0);
}

#[test]
fn a_page_changes_when_another_visitor_acts() {
    let server = start("");
    let first = page(&server, "/?shared", "");
    let second = page(&server, "/?shared", "");
    let mut ann = Socket::open(&server, "");
    let mut bob = Socket::open(&server, "");
    ann.joined(&first);
    bob.joined(&second);
    for value in 1..4 {
        ann.click(&first, "add", count(value));
        assert_eq!(bob.push(&second, "diff"), count(value));
    }
    // The sender was left out: its next frame is the reply to its event.
    ann.click(&first, "nothing", json!({}));
    ends_cleanly(server, 0);
}

#[test]
fn a_service_answers_the_page_that_asked() {
    let server = start("");
    // The HTTP render asks nothing: it has no connection for the answer.
    let first = page(&server, "/?asks", "");
    let second = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    assert_eq!(socket.joined(&first)["d"][0], "0");
    assert_eq!(socket.push(&first, "diff"), count(100));
    socket.joined(&second);
    socket.click(&second, "ask", json!({}));
    assert_eq!(socket.push(&second, "diff"), count(101));
    ends_cleanly(server, 0);
}

#[test]
fn pages_on_one_socket_have_separate_states() {
    let server = start("");
    let first = page(&server, "/", "");
    let second = page(&server, "/?other", "");
    let mut socket = Socket::open(&server, "");
    socket.joined(&first);
    let tree = socket.joined(&second);
    assert_eq!(tree, json!({"s": ["<i>", "</i>"], "d": ["0"]}));
    socket.click(&first, "add", count(1));
    socket.click(&first, "add", count(2));
    socket.click(&second, "add", count(1));

    // One page fails and can come back. The other keeps its state.
    socket.send(&first, "fail");
    socket.push(&first, "phx_error");
    socket.click(&second, "add", count(2));
    assert_eq!(socket.joined(&first)["d"][0], "0");
    ends_cleanly(server, 0);
}

#[test]
fn a_trap_ends_its_own_connection_only() {
    let server = start("");
    let page = page(&server, "/", "");
    let mut other = Socket::open(&server, "");
    other.joined(&page);
    let mut socket = Socket::open(&server, "");
    socket.joined(&page);
    socket.send(&page, "trap");
    closed(&mut socket.client);
    other.click(&page, "add", count(1));
    ends_cleanly(server, 1);
}

#[test]
fn malformed_events_are_refused_and_the_page_goes_on() {
    let server = start("");
    let page = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    socket.joined(&page);
    for payload in [
        json!(null),
        json!([]),
        json!({}),
        json!({"type": "click", "event": "add"}),
        json!({"type": "click", "event": "add", "value": []}),
        json!({"type": "click", "event": "", "value": {}}),
        json!({"type": "click", "event": 1, "value": {}}),
        json!({"type": "click", "event": "n".repeat(256), "value": {}}),
        json!({"type": "other", "event": "add", "value": {}}),
        json!({"event": "add", "value": {}}),
    ] {
        let reference = socket.say(&page.topic, "event", &payload);
        assert_eq!(socket.reply(&reference), refused("invalid"), "{payload}");
    }
    let reference = socket.say(&page.topic, "other", &json!({}));
    assert_eq!(socket.reply(&reference), refused("unknown"));
    socket.click(&page, "add", count(1));
    ends_cleanly(server, 0);
}

#[test]
fn events_beyond_the_rate_are_refused_until_it_passes() {
    let server = start("pages.max_events = 3");
    let page = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    socket.joined(&page);
    let deadline = Instant::now() + Duration::from_secs(20);
    let (mut accepted, mut rejected) = (0, 0);
    // Four accepted with a refusal among them: it recovered.
    while rejected == 0 || accepted < 4 {
        assert!(Instant::now() < deadline);
        let reference = socket.send(&page, "add");
        let (status, response) = socket.reply(&reference);
        if status == "ok" {
            accepted += 1;
            assert_eq!(response, count(accepted));
        } else {
            rejected += 1;
            assert_eq!(response, json!({"reason": "rate"}));
        }
        // Below the connection's own limit on messages.
        std::thread::sleep(Duration::from_millis(20));
    }
    ends_cleanly(server, 0);
}

#[test]
fn a_page_sends_the_browser_elsewhere() {
    let server = start("");
    let elsewhere = json!({"to": "/elsewhere"});
    let away = page(&server, "/?away", "");
    let here = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    // phoenix.js drops pushes that come before the reply to the join.
    socket.joined(&away);
    assert_eq!(socket.push(&away, "redirect"), elsewhere);
    socket.joined(&here);
    let reference = socket.send(&here, "leave");
    assert_eq!(socket.push(&here, "redirect"), elsewhere);
    assert_eq!(socket.reply(&reference), ("ok".to_owned(), json!({})));
    ends_cleanly(server, 0);
}

#[test]
fn a_page_whose_mount_fails_refuses_the_join() {
    let server = start("");
    let broken = page(&server, "/?broken", "");
    let fine = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    assert_eq!(socket.join(&broken.topic, &broken.token).0, "error");
    socket.joined(&fine);
    ends_cleanly(server, 0);
}

#[test]
fn a_page_that_lost_messages_reads_its_sources_again() {
    let server = start_with("settings.mailbox = 1");
    let first = page(&server, "/?shared", "");
    // Slow to render, so that messages arrive meanwhile.
    let second = page(&server, "/?bulky", "");
    let mut ann = Socket::open(&server, "");
    let mut bob = Socket::open(&server, "");
    ann.joined(&first);
    bob.joined(&second);
    ann.click(&first, "burst", json!({}));
    // Whichever messages arrive first, the page then learns of the loss.
    while bob.push(&second, "diff")["diff"]["p"]["0"] != "1000" {}
    ends_cleanly(server, 0);
}

#[test]
fn a_slow_client_gets_every_reply_and_the_latest_state() {
    const CHANGES: i64 = 250;
    const ASKED: usize = 30;
    let server = start("pages.max_events = 400");
    let busy = page(&server, "/?shared", "");
    let bulky = page(&server, "/?bulky", "");
    let mut fast = Socket::open(&server, "");
    let mut slow = Socket::open(&server, "");
    fast.joined(&busy);
    slow.joined(&bulky);
    // Each change gives the unread page 60 KB: 15 MB in all, more than the
    // connection's queue and the kernel's buffers hold.
    for value in 1..=CHANGES {
        fast.click(&busy, "add", count(value));
    }
    let asked: Vec<String> = (0..ASKED).map(|_| slow.send(&bulky, "add")).collect();
    let last = CHANGES + ASKED as i64;
    let (mut answered, mut shown, mut sent, mut note) = (0, 0, 0, String::new());
    while answered < asked.len() || shown < last {
        let (_, event, reference, payload) = slow.hear();
        let diff = if event == "phx_reply" {
            assert_eq!(reference, asked[answered].as_str());
            assert_eq!(payload["status"], "ok");
            answered += 1;
            &payload["response"]["diff"]
        } else {
            assert_eq!(event, "diff");
            &payload["diff"]
        };
        if let Some(value) = diff["p"]["0"].as_str() {
            let value: i64 = value.parse().unwrap();
            assert!(value > shown, "{value} after {shown}");
            shown = value;
        }
        let list = &diff["p"]["1"];
        for text in [&list["a"][0][0], &list["r"]["0"]["0"]] {
            if let Some(text) = text.as_str() {
                sent += 1;
                text.clone_into(&mut note);
            }
        }
    }
    // Otherwise nothing waited, and this tested an ordinary client.
    assert!(sent < CHANGES, "every state was sent");
    // The slow page's own events leave its note as the last change made it.
    let letter = char::from(97 + (CHANGES % 26) as u8);
    assert!(note == letter.to_string().repeat(60000));
    // Once it reads again, it is an ordinary client.
    slow.click(&bulky, "add", count(last + 1));
    ends_cleanly(server, 0);
}

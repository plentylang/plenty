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
        let (mut last, opcode, _, mut payload) = read_frame(&mut self.client);
        assert_eq!(opcode, TEXT, "{payload:?}");
        // Long messages come in several frames.
        while !last {
            let (fin, opcode, _, more) = read_frame(&mut self.client);
            assert_eq!(opcode, 0);
            payload.extend(more);
            last = fin;
        }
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

    /// An event with a value, and its reply. A page that became too large
    /// says so first.
    fn event(&mut self, page: &Page, name: &str, value: Value) -> (String, Value) {
        let payload = json!({"type": "submit", "event": name, "value": value});
        let reference = self.say(&page.topic, "event", &payload);
        loop {
            let (topic, event, answered, mut payload) = self.hear();
            assert_eq!(topic, page.topic);
            if event == "too_large" {
                continue;
            }
            assert_eq!((&*event, answered), ("phx_reply", json!(reference)));
            let status = payload["status"].as_str().unwrap().to_owned();
            return (status, payload["response"].take());
        }
    }

    /// An event with a text.
    fn write(&mut self, page: &Page, name: &str, text: &str) -> (String, Value) {
        let payload = json!({"type": "submit", "event": name, "value": {"text": text}});
        let reference = self.say(&page.topic, "event", &payload);
        self.reply(&reference)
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

/// The server's lines for the operator, once there are as many as `expected`.
fn operator_reads(server: &Server, expected: &[&str]) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let errors = server.errors();
        if errors.lines().count() >= expected.len() || Instant::now() > deadline {
            let lines: Vec<&str> = errors.lines().collect();
            assert_eq!(lines, expected);
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

const OVER: &str = "webapp: live page board is over its limit of 131072 bytes";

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

/// The difference for a board that shows one note, after none.
fn first_note(text: &str) -> Value {
    json!({"diff": {"p": {"1": {"n": 1, "a": [[text]]}}}})
}

#[test]
fn text_that_grows_when_escaped_reaches_every_viewer() {
    let server = start("");
    let mut viewers: Vec<(Page, Socket)> = (0..3)
        .map(|_| (page(&server, "/?shared", ""), Socket::open(&server, "")))
        .collect();
    for (page, socket) in &mut viewers {
        socket.joined(page);
    }
    let (page, socket) = &mut viewers[0];
    let answer = socket.write(page, "say", &"<".repeat(20000));
    assert_eq!(answer, ("ok".to_owned(), json!({})));
    // 20 KB sent, 80 KB shown.
    let shown = first_note(&"&lt;".repeat(20000));
    for (page, socket) in &mut viewers {
        assert!(socket.push(page, "diff") == shown);
        socket.click(page, "nothing", json!({}));
    }
    ends_cleanly(server, 0);
}

#[test]
fn stored_text_that_grows_when_escaped_can_be_joined() {
    let server = start("");
    let page = page(&server, "/?stored", "");
    let text = "&lt;".repeat(20000);
    assert!(page.html.contains(&format!("<li>{text}</li>")));
    let tree = Socket::open(&server, "").joined(&page);
    assert!(tree["d"][1]["e"] == json!([[text]]));
    ends_cleanly(server, 0);
}

#[test]
fn an_update_that_is_too_large_leaves_the_last_page_until_one_fits() {
    let server = start("");
    let page = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    socket.joined(&page);
    // Just below the limit of 128 KiB, then above it.
    let (status, response) = socket.write(&page, "set", &"&".repeat(26000));
    assert_eq!(status, "ok");
    assert!(response == first_note(&"&amp;".repeat(26000)));
    let row = |text: &str| json!({"n": 1, "r": {"0": {"0": text}}});
    let (status, response) = socket.write(&page, "set", "a");
    assert_eq!(
        (status.as_str(), response),
        ("ok", json!({"diff": {"p": {"1": row("a")}}}))
    );

    let too_large = "&".repeat(60000);
    let send = |socket: &mut Socket| {
        let payload = json!({"type": "submit", "event": "set", "value": {"text": too_large}});
        socket.say(&page.topic, "event", &payload)
    };
    let reference = send(&mut socket);
    assert_eq!(socket.push(&page, "too_large"), json!({}));
    assert_eq!(socket.reply(&reference), refused("too_large"));
    // The browser has been told once. Each event is still answered, and handled.
    let reference = socket.send(&page, "add");
    assert_eq!(socket.reply(&reference), refused("too_large"));
    let change = json!({"diff": {"p": {"0": "1", "1": row("b")}}});
    assert_eq!(socket.write(&page, "set", "b"), ("ok".to_owned(), change));
    socket.click(&page, "nothing", json!({}));

    // Back to what the browser shows: an empty difference ends the notice.
    let reference = send(&mut socket);
    assert_eq!(socket.push(&page, "too_large"), json!({}));
    assert_eq!(socket.reply(&reference), refused("too_large"));
    let nothing = json!({"diff": {"p": {}}});
    assert_eq!(socket.write(&page, "set", "b"), ("ok".to_owned(), nothing));
    socket.click(&page, "nothing", json!({}));
    // Once for the page, though it stopped fitting twice.
    let mut other = Socket::open(&server, "");
    let grown = self::page(&server, "/?grown", "");
    assert_eq!(other.join(&grown.topic, &grown.token), refused("too_large"));
    operator_reads(&server, &[OVER, OVER]);
    ends_cleanly(server, 0);
}

#[test]
fn a_broadcast_that_is_too_large_ends_no_page() {
    let server = start("");
    let mut viewers: Vec<(Page, Socket)> = (0..3)
        .map(|_| (page(&server, "/?shared", ""), Socket::open(&server, "")))
        .collect();
    for (page, socket) in &mut viewers {
        socket.joined(page);
    }
    // The sender's page still does not fit when the second text is answered.
    for (text, answer, event, payload) in [
        (
            "&".repeat(60000),
            ("ok".to_owned(), json!({})),
            "too_large",
            json!({}),
        ),
        (
            "x".to_owned(),
            refused("too_large"),
            "diff",
            first_note("x"),
        ),
    ] {
        let (page, socket) = &mut viewers[0];
        assert_eq!(socket.write(page, "say", &text), answer);
        for (page, socket) in &mut viewers {
            assert_eq!(socket.push(page, event), payload);
        }
    }
    ends_cleanly(server, 0);
}

#[test]
fn a_page_too_large_to_join_is_refused_as_such() {
    let server = start("");
    // The HTML fails instead of showing a page that could never join.
    assert_ne!(get(&server, "/?huge", "").status, 200);
    let page = page(&server, "/?grown", "");
    let mut socket = Socket::open(&server, "");
    assert_eq!(socket.join(&page.topic, &page.token), refused("too_large"));
    let handler = "webapp: a request handler returned an error";
    operator_reads(&server, &[handler, OVER]);
    ends_cleanly(server, 0);
}

#[test]
fn a_page_of_too_many_values_is_refused_like_a_long_one() {
    let server = start("");
    let mut socket = Socket::open(&server, "");
    // The most values that fit, in a tree far below the limit.
    let full = page(&server, "/?full", "");
    let tree = socket.joined(&full).to_string();
    assert!(tree.len() < 20000, "{}", tree.len());
    // One more value fails the HTML, or the join if it comes only then.
    assert_ne!(get(&server, "/?over", "").status, 200);
    let later = page(&server, "/?later", "");
    assert_eq!(
        socket.join(&later.topic, &later.token),
        refused("too_large")
    );
    // The other page on the connection goes on.
    socket.click(&full, "nothing", json!({}));
    let handler = "webapp: a request handler returned an error";
    operator_reads(&server, &[handler, OVER]);
    ends_cleanly(server, 0);
}

#[test]
fn a_difference_longer_than_the_page_is_sent_as_the_page() {
    // Each of 200 rows takes 81 bytes in the tree, and about 88 to change.
    let server = start("pages.max_tree = 16384");
    let page = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    socket.joined(&page);
    for value in ["1", "2", "3"] {
        let (status, response) = socket.event(&page, "rows", json!({"count": 200, "marks": 15}));
        assert_eq!(status, "ok", "{response}");
        let diff = &response["diff"];
        let rows = json!(vec![[value.to_owned() + &"&amp;".repeat(15)]; 200]);
        if value == "1" {
            assert!(diff["p"]["1"]["a"] == rows);
        } else {
            assert_eq!(diff["s"], json!(["<b>", "</b><ul>", "</ul>"]));
            assert!(diff["d"][0] == value && diff["d"][1]["e"] == rows);
        }
    }
    ends_cleanly(server, 0);
}

#[test]
fn a_page_is_told_that_its_message_was_dropped() {
    let server = start_with("settings.server.heap_limit = 67108864");
    let page = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    socket.joined(&page);
    socket.click(&page, "swamp", json!({}));
    // `missed` sets the count to 1000.
    let change = json!({"diff": {"p": {"0": "1000"}}});
    assert_eq!(socket.push(&page, "diff"), change);
    socket.click(&page, "nothing", json!({}));
    ends_cleanly(server, 0);
}

#[test]
fn a_page_with_the_longest_name_is_reported_in_full() {
    let name = "n".repeat(64);
    let source = SITE.replace("b\"board\"", &format!("b\"{name}\""));
    let server = Server::start_program(&source);
    let page = page(&server, "/?grown", "");
    let mut socket = Socket::open(&server, "");
    assert_eq!(socket.join(&page.topic, &page.token), refused("too_large"));
    operator_reads(&server, &[&OVER.replace("board", &name)]);
    ends_cleanly(server, 0);
}

#[test]
fn small_updates_do_not_build_a_page_that_cannot_be_joined() {
    let server = start("pages.max_tree = 2000");
    let page = page(&server, "/", "");
    let mut socket = Socket::open(&server, "");
    let empty = socket.joined(&page).to_string().len();
    // Each note adds ["..."] and a comma to the tree, whatever its update takes.
    let note = "&".repeat(100);
    let fitting = (2000 - empty + 1) / 505;
    for _ in 0..fitting {
        let (status, response) = socket.event(&page, "note", json!({"text": note}));
        assert_eq!(status, "ok", "{response}");
    }
    let (status, response) = socket.event(&page, "note", json!({"text": note}));
    assert_eq!((status, response), refused("too_large"));
    let (status, _) = socket.event(&page, "set", json!({"text": note}));
    assert_eq!(status, "ok");
    ends_cleanly(server, 0);
}

#[test]
fn a_page_that_publishes_more_than_fits_while_joining_goes_on() {
    let server = start_with("settings.max_tasks = 2");
    let page = page(&server, "/?busy", "");
    let mut socket = Socket::open(&server, "");
    socket.joined(&page);
    // What did not fit is published once there is room.
    let mut shown = json!(null);
    while shown != "3" {
        shown = socket.push(&page, "diff")["diff"]["p"]["0"].take();
    }
    socket.click(&page, "nothing", json!({}));
    ends_cleanly(server, 0);
}

/// Pages on one socket, as many as the default allows.
fn full_socket(server: &Server) -> (Socket, Vec<Page>) {
    let mut socket = Socket::open(server, "");
    let pages: Vec<Page> = (0..4).map(|_| page(server, "/", "")).collect();
    for page in &pages {
        socket.joined(page);
    }
    (socket, pages)
}

#[test]
fn a_connection_holds_a_limited_number_of_pages() {
    let server = start("");
    let (mut socket, pages) = full_socket(&server);
    let more = page(&server, "/", "");
    assert_eq!(socket.join(&more.topic, &more.token), refused("too_many"));
    for page in &pages {
        socket.click(page, "add", count(1));
    }
    // Leaving one makes room.
    let reference = socket.say(&pages[0].topic, "phx_leave", &json!({}));
    assert_eq!(socket.reply(&reference).0, "ok");
    socket.push(&pages[0], "phx_close");
    socket.joined(&more);
    ends_cleanly(server, 0);
}

#[test]
fn many_rows_and_a_text_of_ampersands_end_no_page() {
    let server = start("");
    let rows = || ("rows", json!({}));
    let text = |name, text: &str, count| (name, json!({"text": text.repeat(count)}));
    for events in [
        vec![text("set", "&", 60000), rows(), text("set", "&", 20000)],
        vec![rows(), text("note", "a", 20000), text("note", "&", 60000)],
        vec![rows(), text("note", "&", 20000)],
        vec![rows(), text("note", "a", 60000), text("note", "a", 60000)],
        vec![text("note", "a", 60000); 4],
    ] {
        let page = page(&server, "/", "");
        let mut socket = Socket::open(&server, "");
        socket.joined(&page);
        for (name, value) in events {
            let (status, response) = socket.event(&page, name, value);
            assert!(status == "ok" || response["reason"] == "too_large");
        }
        let small = json!({"text": "short"});
        assert_eq!(socket.event(&page, "set", small).0, "ok");
    }
    ends_cleanly(server, 0);
}

#[test]
fn the_largest_pages_fit_a_full_connection() {
    let server = start("");
    let (mut socket, pages) = full_socket(&server);
    // Each row takes 65 bytes of the context, and the rest of it 202: the list,
    // the count, the root and two keys of five letters.
    for value in [
        json!({"count": 2013}),
        json!({"count": 2014}),
        json!({"count": 2013}),
    ] {
        for page in &pages {
            let expected = if value["count"] == 2013 {
                "ok"
            } else {
                "error"
            };
            let (status, response) = socket.event(page, "rows", value.clone());
            assert_eq!(status, expected, "{response}");
        }
    }
    for _ in 0..3 {
        for page in &pages {
            let (status, response) = socket.event(page, "set", json!({"text": "&".repeat(25000)}));
            assert_eq!(status, "ok", "{response}");
        }
    }
    ends_cleanly(server, 0);
}

#[test]
fn any_events_on_a_full_connection_end_no_page() {
    let server = start("pages.max_events = 1000");
    for seed in 1..=3u64 {
        let (mut socket, pages) = full_socket(&server);
        let mut state = seed;
        let mut next = |most: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % most as u64) as usize
        };
        for step in 0..100 {
            let page = &pages[next(4)];
            let (name, value) = if next(3) == 0 {
                let rows = [10, 500, 1000, 2013, 9000][next(5)];
                ("rows", json!({"count": rows}))
            } else {
                let (text, bytes) = [("a", 1), ("&", 1), ("<", 1), ("\"", 2), ("\\", 2)][next(5)];
                let text = text.repeat(next(60000 / bytes));
                (["set", "note"][next(2)], json!({"text": text}))
            };
            let (status, response) = socket.event(page, name, value);
            assert!(
                status == "ok" || response["reason"] == "too_large",
                "seed {seed}, step {step}: {response}"
            );
        }
    }
    ends_cleanly(server, 0);
}

#[test]
fn a_message_with_too_many_values_fails_alone() {
    let server = start("");
    let (mut socket, pages) = full_socket(&server);
    let refusal = ("error".to_owned(), json!({"reason": "too many values"}));
    let mut nested = json!(0);
    for _ in 0..40 {
        nested = json!([nested]);
    }
    let deep: Value = std::iter::repeat_n(json!([[[[[[[[0]]]]]]]]), 2000).collect();
    let empty: Value = std::iter::repeat_n(json!([]), 20000).collect();
    for hostile in [nested, deep, empty] {
        for page in &pages {
            let answer = socket.event(page, "add", json!({"text": hostile}));
            assert_eq!(answer, refusal);
        }
    }
    // Every page still works, and none has seen those events.
    for page in &pages {
        socket.click(page, "nothing", json!({}));
    }
    // A form of 1000 fields is fine.
    let form: serde_json::Map<String, Value> =
        (0..1000).map(|at| (format!("f{at}"), json!("x"))).collect();
    let (status, response) = socket.event(&pages[0], "nothing", Value::Object(form));
    assert_eq!(status, "ok", "{response}");
    ends_cleanly(server, 0);
}

#[test]
fn a_tree_that_no_frame_holds_is_refused_at_the_start() {
    // A frame holds pending_output less 5376 bytes, of which 13 go to the
    // object around a page.
    let server = start_with(
        "early = CancellationToken().unwrap()
    early.cancel()
    for limit in [60147, 60148].unwrap():
        mut small = settings.copy().unwrap()
        small.server.pending_output = 65536
        mut pages = app.pages.copy().unwrap()
        pages.max_tree = Positive.try_from(limit).unwrap()
        pages.prepare(&mut small).unwrap()
        other = std.net.listen(&std.net.loopback_v4(0u16), 1).unwrap()
        match std.actor.webapp.serve_with_services(other, Nothing, app.duplicate().unwrap(), small, &early, Nothing):
            case Ok(_):
                print(\"served\", limit).unwrap()
            case Err(cause):
                print(cause, limit).unwrap()",
    );
    let summary = server.finish();
    assert!(summary.contains("served 60147"), "{summary}");
    assert!(summary.contains("InvalidConfig 60148"), "{summary}");
}

#[test]
fn a_heap_limit_too_small_for_the_pages_is_refused() {
    // 768 KiB, four times pending_output, and 40 times max_tree.
    let needed = 786432 + 4 * 270336 + 40 * 131072;
    let server = start_with(&format!(
        "early = CancellationToken().unwrap()
    early.cancel()
    for limit in [{needed}, {}].unwrap():
        mut tight = settings.copy().unwrap()
        tight.server.heap_limit = limit
        other = std.net.listen(&std.net.loopback_v4(0u16), 1).unwrap()
        match std.actor.webapp.serve_with_services(other, Nothing, app.duplicate().unwrap(), tight, &early, Nothing):
            case Ok(_):
                print(\"served\", limit).unwrap()
            case Err(cause):
                print(cause, limit).unwrap()",
        needed - 1
    ));
    let summary = server.finish();
    assert!(summary.contains(&format!("served {needed}")), "{summary}");
    let refused = format!("InvalidConfig {}", needed - 1);
    assert!(summary.contains(&refused), "{summary}");
}

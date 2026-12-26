//! `std.actor.webapp.session`, through the cookies it writes and reads.
mod support;

use super::test_std_actor_http_server::{Server, response};
use std::io::Write;

const FIXTURE: &str = include_str!("fixtures/actor_webapp/session.plenty");

fn run(body: &str) -> String {
    let body: String = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect();
    support::run_file_stdout(&format!(
        "{FIXTURE}\ndef main() -> Result[(), Fault]:\n{body}    Ok(())\n"
    ))
    .replace("std.actor.webapp.session.SessionError.", "")
}

#[test]
fn a_session_lasts_its_lifetime() {
    let output = run(r#"
mut sessions = named("chat")?
cookie = sessions.start(b"user:7", &at(1000))?
print(cookie[:12]?, cookie[cookie.find(";").unwrap():]?)?
show(&sessions, [pair(&cookie)?]?, 1000)?
show(&sessions, [pair(&cookie)?]?, 87399)?
show(&sessions, [pair(&cookie)?]?, 87400)?
sessions.lifetime = std.time.seconds(60u32)
short = sessions.start(b"user:8", &at(1000))?
print(short[short.find(";").unwrap():]?)?
show(&sessions, [pair(&short)?]?, 1059)?
show(&sessions, [pair(&short)?]?, 1060)?
print(sessions.end()?)?
show(&sessions, [pair(&sessions.end()?)?]?, 1000)?
"#);
    assert_eq!(
        output,
        "__Host-chat= ; Path=/; Max-Age=86400; Secure; HttpOnly; SameSite=Lax\n\
         user:7 null\nuser:7 null\nnone\n\
         ; Path=/; Max-Age=60; Secure; HttpOnly; SameSite=Lax\n\
         user:8 null\nnone\n\
         __Host-chat=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax\nnone"
    );
}

#[test]
fn plain_http_leaves_out_secure_and_its_prefix() {
    let output = run(r#"
secure = named("chat")?
mut plain = named("chat")?
plain.allow_plain_http()
cookie = plain.start(b"user:7", &at(0))?
print(cookie[:5]?, cookie[cookie.find(";").unwrap():]?)?
print(plain.end()?)?
show(&plain, [pair(&cookie)?]?, 0)?
show(&plain.copy()?, [pair(&cookie)?]?, 0)?
# Another site on the domain can set the plain name, so HTTPS ignores it.
show(&secure, [pair(&cookie)?]?, 0)?
"#);
    assert_eq!(
        output,
        "chat= ; Path=/; Max-Age=86400; HttpOnly; SameSite=Lax\n\
         chat=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax\n\
         user:7 null\nuser:7 null\nnone"
    );
}

#[test]
fn an_absent_altered_or_foreign_cookie_is_no_session() {
    let output = run(r#"
sessions = named("chat")?
good = pair(&sessions.start(b"user:7", &at(0))?)?
show(&sessions, []?, 0)?
show(&sessions, ["__Host-chat="]?, 0)?
show(&sessions, ["__Host-chat=x"]?, 0)?
show(&sessions, [(good + "A")?]?, 0)?
show(&sessions, [good[:-1]?]?, 0)?
# Signed by the same keys under another name, or by other keys.
other = pair(&named("shop")?.start(b"user:1", &at(0))?)?
show(&sessions, [("__Host-chat=" + &other[12:])?]?, 0)?
foreign = std.actor.webapp.session.sessions(std.actor.webapp.token.keys(second)?, "chat")?
show(&sessions, [pair(&foreign.start(b"user:1", &at(0))?)?]?, 0)?
show(&sessions, [good]?, -1)?
# Found among other cookies, in either field.
show(&sessions, ["a=1; b=2", ("c=3; " + good)?]?, 0)?
"#);
    assert_eq!(
        output,
        format!("{}InvalidTime\nuser:7 null", "none\n".repeat(7))
    );
}

#[test]
fn repeated_session_cookies_are_no_session() {
    let output = run(r#"
sessions = named("chat")?
good = pair(&sessions.start(b"user:7", &at(0))?)?
both = (good + "; __Host-chat=x")?
show(&sessions, [both]?, 0)?
show(&sessions, ["__Host-chat=x", good]?, 0)?
show(&sessions, [good, good]?, 0)?
mut many = good
for _ in range(256):
    many = (many + "; a=1")?
show(&sessions, [many]?, 0)?
"#);
    assert_eq!(output, "none\nnone\nnone\nnone");
}

#[test]
fn names_claims_and_times_have_limits() {
    let output = run(r#"
for name in ["", "a b", "a;b", "a=b", "é", "__Host-a", "__Secure-a", "__a"]?:
    print(named(name).is_err())?
print(str.repr(std.actor.webapp.session.sessions(std.actor.webapp.token.keys(first)?, ""))?)?
longest = "n".repeat(64)?
print(named(&longest).is_ok(), named(&(longest + "n")?).is_err())?
sessions = named(&longest)?
# Two quotes complete the 2048 bytes.
text = Json.Text("x".repeat(2046)?)
mut identity = std.bytes.empty()?
identity.resize(255, 255u8)?
full = sessions.start(&identity, &at(0), Some(&text))?
print(full.byte_len() <= 4096)?
found = sessions.read(&request([pair(&full)?]?)?, &at(0))?.unwrap()
print(std.bytes.from_bytes(found.identity())? == identity, std.json.encode(&found.claims()?, &std.json.limits())?.len())?
kept = found.copy()?
drop(found)
print(std.bytes.from_bytes(kept.identity())? == identity)?
print(str.repr(sessions.start(b"", &at(0)))?)?
identity.push(255u8)?
print(str.repr(sessions.start(&identity, &at(0)))?)?
for size in [2047, 9000]?:
    long = Json.Text("x".repeat(size)?)
    print(str.repr(sessions.start(b"a", &at(0), Some(&long)))?)?
twice = Json.Object([Member("a", Json.Int(1)), Member("a", Json.Int(2))]?)
print(str.repr(sessions.start(b"a", &at(0), Some(&twice)))?)?
infinite = Json.Float(f64.INF)
print(str.repr(sessions.start(b"a", &at(0), Some(&infinite)))?)?
print(str.repr(sessions.start(b"a", &at(-1)))?)?
print(str.repr(sessions.start(b"a", &at(i64.MAX)))?)?
print(std.report.to_string(&SessionError.TooLarge, 256, 4)?)?
"#);
    let lines: Vec<_> = output.lines().collect();
    let mut expected = vec!["True"; 8];
    expected.extend(["InvalidName", "True True", "True", "True 2048", "True"]);
    expected.extend(["InvalidIdentity", "InvalidIdentity"]);
    expected.extend(["TooLarge"; 2]);
    expected.extend([
        "InvalidClaims",
        "InvalidClaims",
        "InvalidTime",
        "InvalidTime",
    ]);
    expected.push("session claims are longer than 2048 bytes of JSON");
    assert_eq!(lines.len(), expected.len(), "{output}");
    for (line, part) in lines.iter().zip(expected) {
        assert!(line.contains(part), "{part}: {line}");
    }
}

/// The settings live in an actor node, and every call is valid in a callback.
#[test]
fn an_actor_handler_starts_reads_and_ends_a_session() {
    let server = Server::start(
        include_str!("fixtures/actor_webapp/session_actor.plenty"),
        &[],
    );
    let ask = |path: &str, cookie: &str| {
        let mut client = server.connect();
        write!(
            client.get_mut(),
            "GET {path} HTTP/1.1\r\nHost: x\r\nCookie: {cookie}\r\n\r\n"
        )
        .unwrap();
        String::from_utf8(response(&mut client, false).body).unwrap()
    };
    let started = ask("/login", "a=1");
    let pair = started.split(';').next().unwrap();
    assert!(started.contains("; HttpOnly"), "{started}");
    assert_eq!(ask("/", pair), "user:7 dark");
    assert_eq!(ask("/", "a=1"), "nobody");
    assert!(ask("/logout", pair).contains("Max-Age=0"));
    server.finish();
}

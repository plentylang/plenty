//! `std.actor.webapp.token`. The known answers were computed with Python's
//! `hmac` from the format on the module's reference page.
mod support;

use super::test_std_actor_http_server::{Server, response};
use std::io::Write;

const FIXTURE: &str = include_str!("fixtures/actor_webapp/token.plenty");

/// Secret `first`, purpose "live", payload "user:7", expiry 1061.
const KNOWN: &str = "AQAAAAAAAAQldXNlcjo31AnCYh6Lh3hGU3j_Ae3PkkLZqpfzLiidE2ZCEEdigtk";

fn run(body: &str) -> String {
    let body: String = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect();
    support::run_file_stdout(&format!(
        "{FIXTURE}\ndef main() -> Result[(), Fault]:\n{body}    Ok(())\n"
    ))
    .replace("std.actor.webapp.token.TokenError.", "")
        + "\n"
}

#[test]
fn signs_the_documented_format_and_expires_on_time() {
    let output = run(&r#"
keys = std.actor.webapp.token.keys(first)?
# A fraction of a second rounds the expiry up.
print(keys.sign("live", b"user:7", &Timestamp(1000, 5u32), &std.time.seconds(60u32))?)?
print(keys.sign("live", b"user:7", &at(1001), &std.time.seconds(60u32))?)?
for now in [0, 1060, 1061, 1062, i64.MAX]?:
    show(keys.verify("live", "KNOWN", &Timestamp(now, 999999999u32)))?
show(keys.verify("live", "KNOWN", &at(-1)))?
"#
    .replace("KNOWN", KNOWN));
    assert_eq!(
        output,
        format!("{KNOWN}\n{KNOWN}\nok user:7\nok user:7\nExpired\nExpired\nExpired\nInvalidTime\n")
    );
}

#[test]
fn purpose_and_secret_must_match() {
    let output = run(&r#"
keys = std.actor.webapp.token.keys(first)?
for purpose in ["Live", "liv", "liveu", "live ", "live\0", "socket"]?:
    show(keys.verify(purpose, "KNOWN", &at(0)))?
# The boundary between purpose and content is authenticated.
one = keys.sign("ab", b"c", &at(0), &std.time.seconds(9u32))?
show(keys.verify("a", &one, &at(0)))?
show(std.actor.webapp.token.keys(second)?.verify("live", "KNOWN", &at(0)))?
# An expired token for another purpose says nothing about its expiry.
show(keys.verify("socket", "KNOWN", &at(9999)))?
"#
    .replace("KNOWN", KNOWN));
    assert_eq!(output, "Invalid\n".repeat(9));
}

#[test]
fn a_previous_secret_verifies_but_never_signs() {
    let output = run(&r#"
mut keys = std.actor.webapp.token.keys(second)?
keys.accept_previous(first)?
show(keys.verify("live", "KNOWN", &at(0)))?
show(keys.verify("live", "KNOWN", &at(1061)))?
show(keys.verify("other", "KNOWN", &at(0)))?
fresh = keys.sign("live", b"new", &at(0), &std.time.seconds(9u32))?
show(keys.verify("live", &fresh, &at(0)))?
show(std.actor.webapp.token.keys(second)?.verify("live", &fresh, &at(0)))?
show(std.actor.webapp.token.keys(first)?.verify("live", &fresh, &at(0)))?
# A second rotation retires the first secret.
keys.accept_previous(b"a third secret of thirty-two by.")?
show(keys.verify("live", "KNOWN", &at(0)))?
"#
    .replace("KNOWN", KNOWN));
    assert_eq!(
        output,
        "ok user:7\nExpired\nInvalid\nok new\nok new\nInvalid\nInvalid\n"
    );
}

/// Every token one byte edit away from a good one is refused, except the
/// token itself.
#[test]
fn no_altered_token_verifies() {
    let output = run(&r#"
keys = std.actor.webapp.token.keys(first)?
good = std.bytes.from_text("KNOWN")?
mut accepted = 0
mut other = 0
unchecked:
    for index in range(good.len()):
        for value in range(1, 128):
            mut changed = good.copy()?
            changed.set(index, u8(value))
            mut longer = std.bytes.from_bytes(&good[:index])?
            longer.push(u8(value))?
            longer.extend(&good[index:])?
            for candidate in [changed, longer]?:
                match keys.verify("live", &candidate.to_text()?, &at(0)):
                    case Ok(_):
                        accepted += 1
                    case Err(TokenError.Invalid):
                        pass
                    case Err(TokenError.Malformed):
                        pass
                    case Err(_):
                        other += 1
        if keys.verify("live", &std.bytes.to_text(&good[:index])?, &at(0)).is_ok():
            accepted += 1
print(good.len(), accepted, other)?
for text in ["", "=", "KNOWN=", " KNOWN", "KNOWN\n", "é", "...."]?:
    show(keys.verify("live", text, &at(0)))?
"#
    .replace("KNOWN", KNOWN));
    let size = KNOWN.len();
    assert_eq!(
        output,
        format!("{size} {size} 0\n{}", "Malformed\n".repeat(7))
    );
}

#[test]
fn an_authentic_token_of_another_version_is_invalid() {
    // Version 2, otherwise as KNOWN, with a correct tag.
    let output = run(r#"
mut raw = std.bytes.from_bytes(b"\x02\x00\x00\x00\x00\x00\x00\x04\x25x")?
tag = std.crypto.hmac_sha256(first, &std.bytes.join(b"", &[std.bytes.from_bytes(b"std.actor.webapp.token\x00\x04live")?, raw.copy()?]?)?).unwrap()
raw.extend(&tag)?
show(std.actor.webapp.token.keys(first)?.verify("live", &std.encoding.base64url_text(&raw)?, &at(0)))?
raw.set(0, 1u8)
show(std.actor.webapp.token.keys(first)?.verify("live", &std.encoding.base64url_text(&raw)?, &at(0)))?
"#);
    assert_eq!(output, "Malformed\nInvalid\n");
}

#[test]
fn sizes_and_times_have_limits() {
    let output = run(r#"
keys = std.actor.webapp.token.keys(first)?
hour = std.time.seconds(3600u32)
mut big = std.bytes.empty()?
big.resize(std.actor.webapp.token.max_payload, 255u8)?
token = keys.sign("p", &big, &at(0), &hour)?
print(keys.verify("p", &token, &at(0))? == big)?
print(keys.verify("p", &keys.sign("p", b"", &at(0), &hour)?, &at(0))?.len())?
big.push(0u8)?
print(str.repr(keys.sign("p", &big, &at(0), &hour))?)?
longer = (token + "AAAA")?
show(keys.verify("p", &longer, &at(0)))?
mut name = std.bytes.empty()?
name.resize(255, 112u8)?
print(keys.sign(&name.to_text()?, b"", &at(0), &hour).is_ok())?
name.push(112u8)?
print(str.repr(keys.sign(&name.to_text()?, b"", &at(0), &hour))?)?
print(str.repr(keys.sign("", b"", &at(0), &hour))?)?
show(keys.verify("", &token, &at(0)))?
print(str.repr(keys.sign("p", b"", &at(-1), &hour))?)?
print(str.repr(keys.sign("p", b"", &at(i64.MAX), &hour))?)?
print(str.repr(keys.sign("p", b"", &Timestamp(i64.MAX, 1u32), &std.time.seconds(0u32)))?)?
print(str.repr(keys.sign("p", b"", &Timestamp(0, 1000000000u32), &hour))?)?
print(str.repr(std.actor.webapp.token.keys(&first[:31]))?)?
print(str.repr(keys)?)?
print(std.report.to_string(&TokenError.Expired, 256, 4)?)?
"#);
    let lines: Vec<_> = output.lines().collect();
    let expected = [
        "True",
        "0",
        "TooLarge",
        "Malformed",
        "True",
        "InvalidPurpose",
        "InvalidPurpose",
        "InvalidPurpose",
        "InvalidTime",
        "InvalidTime",
        "InvalidTime",
        "InvalidTime",
        "InvalidSecret",
        "@redacted",
        "token has expired",
    ];
    assert_eq!(lines.len(), expected.len(), "{output}");
    for (line, part) in lines.iter().zip(expected) {
        assert!(line.contains(part), "{part}: {line}");
    }
    assert!(!output.contains("0123456789abcdef"));
}

#[test]
fn json_claims_round_trip_and_fail_distinctly() {
    let output = run(r#"
keys = std.actor.webapp.token.keys(first)?
hour = std.time.seconds(3600u32)
text = "{\"page\":\"counter\",\"id\":7,\"user\":null,\"session\":{\"tags\":[\"é\",1.5,true]}}"
claims = std.json.parse_text(text, &std.json.limits())?
token = keys.sign_json("live", &claims, &at(0), &hour)?
print(std.json.encode_text(&keys.verify_json("live", &token, &at(3599))?, &std.json.limits())? == text)?
# The same token read as bytes.
show(keys.verify("live", &token, &at(0)))?
print(json(keys.verify_json("live", &token, &at(3600))))?
print(json(keys.verify_json("socket", &token, &at(0))))?
print(json(std.actor.webapp.token.keys(second)?.verify_json("live", &token, &at(0))))?
print(json(keys.verify_json("live", "not a token", &at(0))))?
for payload in ["", "{", "{} {}", "{\"a\":1,\"a\":2}"]?:
    raw = keys.sign("live", payload.as_bytes(), &at(0), &hour)?
    print(json(keys.verify_json("live", &raw, &at(0))))?
mut long = std.bytes.empty()?
long.resize(4094, 120u8)?
fits = Json.Text(long.to_text()?)
print(json(keys.verify_json("live", &keys.sign_json("live", &fits, &at(0), &hour)?, &at(0))))?
long.push(120u8)?
print(str.repr(keys.sign_json("live", &Json.Text(long.to_text()?), &at(0), &hour))?)?
print(str.repr(keys.sign_json("live", &Json.Float(f64.INF), &at(0), &hour))?)?
"#);
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines[0], "True");
    assert!(lines[1].starts_with("ok {\"page\":\"counter\""));
    assert_eq!(
        &lines[2..11],
        [
            "Expired",
            "Invalid",
            "Invalid",
            "Malformed",
            "Malformed",
            "Malformed",
            "Malformed",
            "Malformed",
            "ok"
        ]
    );
    assert!(lines[11].contains("TooLarge"), "{output}");
    assert!(lines[12].contains("InvalidClaims"), "{output}");
}

/// Signing and verifying are allowed in actor callbacks, and a factory can
/// read the secret from the environment.
#[test]
fn an_actor_handler_signs_and_verifies() {
    let server = Server::start(
        include_str!("fixtures/actor_webapp/token_actor.plenty"),
        &[],
    );
    // Answering at the head ends the connection.
    let ask = |path: &str| {
        let mut client = server.connect();
        write!(client.get_mut(), "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        String::from_utf8(response(&mut client, false).body).unwrap()
    };
    let token = ask("/sign");
    assert_eq!(ask(&format!("/{token}")), "user:7");
    assert_eq!(ask(&format!("/{token}A")), "refused");
    server.finish();
}

#[test]
fn a_secret_from_the_environment_is_checked_at_startup() {
    let source = r#"
import std.actor.webapp.token
import std.time
from std.actor.webapp.token import TokenError
from std.time import Timestamp

def main() -> Result[(), AllocError | IoError | TokenError]:
    keys = std.actor.webapp.token.keys_from_env("PLENTY_TEST_SECRET")?
    print(keys.sign("live", b"user:7", &Timestamp(1001, 0u32), &std.time.seconds(60u32))?)?
    Ok(())
"#;
    let (_dir, program) = support::build_file(source);
    let run = |secret: Option<&str>| {
        let mut command = std::process::Command::new(&program);
        command.env_remove("PLENTY_TEST_SECRET");
        if let Some(secret) = secret {
            command.env("PLENTY_TEST_SECRET", secret);
        }
        command.output().unwrap()
    };
    let output = run(Some("0123456789abcdef0123456789abcdef"));
    assert!(output.status.success());
    assert_eq!(output.stdout, format!("{KNOWN}\n").as_bytes());
    let short = "0123456789abcdef0123456789abcde";
    for (secret, message) in [
        (None, "MissingSecret"),
        (Some(""), "InvalidSecret"),
        (Some(short), "InvalidSecret"),
    ] {
        let output = run(secret);
        let error = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{error}");
        assert!(error.contains(message), "{error}");
        assert!(!error.contains(short), "{error}");
    }
}

#[test]
fn a_copy_has_both_secrets_and_is_independent() {
    let output = run(r#"
hour = std.time.seconds(3600u32)
old = std.actor.webapp.token.keys(second)?
mut keys = std.actor.webapp.token.keys(first)?
only = keys.copy()?
keys.accept_previous(second)?
both = keys.copy()?
print(str.repr(only)?, str.repr(both)?)?
current = keys.sign("p", b"new", &at(0), &hour)?
previous = old.sign("p", b"old", &at(0), &hour)?
print(both.sign("p", b"new", &at(0), &hour)? == current)?
show(both.verify("p", &current, &at(0)))?
show(both.verify("p", &previous, &at(0)))?
# Copied before the previous secret was added.
show(only.verify("p", &current, &at(0)))?
show(only.verify("p", &previous, &at(0)))?
drop(keys)
show(both.verify("p", &previous, &at(0)))?
"#);
    assert_eq!(
        output,
        "std.actor.webapp.token.Keys(@redacted) std.actor.webapp.token.Keys(@redacted)\nTrue\nok new\nok old\nok new\nInvalid\nok old\n"
    );
}

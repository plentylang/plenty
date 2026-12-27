//! `std.actor.webapp.{site,reply,page}` over real sockets, and the page writer
//! on its own.
mod support;

use super::test_std_actor_http_server::{COMMON, Reply, Server, closed, counter, response};
use std::io::{BufReader, Write};
use std::net::TcpStream;

const SITE: &str = include_str!("fixtures/actor_webapp/site.plenty");
const REPLIES: &str = include_str!("fixtures/actor_webapp/replies.plenty");
const SCRIPT: &[u8] = b"/* a script larger than the output queue */";

const ORIGIN: &str = "Origin: http://x\r\n";

type Client = BufReader<TcpStream>;

fn send(client: &mut Client, method: &str, path: &str, extra: &str, body: &[u8]) -> Reply {
    let head = format!("{method} {path} HTTP/1.1\r\nHost: x\r\n{extra}\r\n");
    client.get_mut().write_all(head.as_bytes()).unwrap();
    client.get_mut().write_all(body).unwrap();
    response(client, method == "HEAD")
}

fn get(client: &mut Client, path: &str) -> Reply {
    send(client, "GET", path, "", b"")
}

#[test]
fn pages_and_assets_share_one_connection() {
    let server = Server::start(SITE, &[]);
    let mut client = server.connect();

    let page = get(&mut client, "/");
    assert_eq!(page.status, 200);
    assert_eq!(
        page.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(page.header("cache-control"), Some("no-store"));
    assert_eq!(page.header("x-content-type-options"), Some("nosniff"));
    let policy = page.header("content-security-policy").unwrap();
    assert!(policy.contains("default-src 'self'"), "{policy}");
    assert!(!policy.contains("unsafe"), "{policy}");
    assert_eq!(
        String::from_utf8(page.body).unwrap(),
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>Tom &amp; &lt;Jerry&gt;</title>\n\
         <link rel=\"stylesheet\" href=\"/app.css\">\n\
         <script defer src=\"/app.js\"></script>\n\
         </head>\n<body>\n\
         <div data-live=\"home&quot;\" data-session=\"a&amp;b\"><p>hello</p></div>\n\
         </body>\n</html>\n"
    );

    let script = get(&mut client, "/app.js");
    assert_eq!(script.status, 200);
    assert_eq!(script.body, SCRIPT);
    assert_eq!(
        script.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(script.header("cache-control"), Some("no-cache"));
    let tag = script.header("etag").unwrap().to_string();
    assert!(tag.starts_with('"') && tag.ends_with('"') && tag.len() > 2);

    let style = get(&mut client, "/app.css");
    assert_eq!(
        style.header("content-type"),
        Some("text/css; charset=utf-8")
    );
    assert!(style.header("cache-control").unwrap().contains("immutable"));
    assert_ne!(style.header("etag"), Some(tag.as_str()));

    // The assets that these were copied from answer HEAD requests here.
    let original = send(&mut client, "HEAD", "/app.js", "", b"");
    assert_eq!(original.header("etag"), Some(tag.as_str()));

    for (condition, status) in [
        (tag.clone(), 304),
        (format!("W/{tag}"), 304),
        (format!("\"other\" ,\t{tag}"), 304),
        ("*".to_string(), 304),
        ("\"other\"".to_string(), 200),
        (tag.trim_matches('"').to_string(), 200),
        (String::new(), 200),
    ] {
        let field = format!("If-None-Match: {condition}\r\n");
        let reply = send(&mut client, "GET", "/app.js", &field, b"");
        assert_eq!(reply.status, status, "{condition}");
        assert_eq!(reply.header("etag"), Some(tag.as_str()));
        assert_eq!(reply.header("cache-control"), Some("no-cache"));
    }

    // Larger than the 4096-byte output queue.
    let large = get(&mut client, "/large");
    assert_eq!(large.body, vec![b'x'; 20000]);
    let head = send(&mut client, "HEAD", "/large", "", b"");
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some("20000"));
    assert!(head.body.is_empty());
    let head = send(&mut client, "HEAD", "/app.js", "", b"");
    assert_eq!(head.header("etag"), Some(tag.as_str()));

    assert_eq!(get(&mut client, "/empty").body, b"");
    assert_eq!(get(&mut client, "/missing").status, 404);
    assert_eq!(get(&mut client, "/users/a%2Fb").body, b"a%2Fb");
    let refused = send(&mut client, "DELETE", "/users/7", ORIGIN, b"");
    assert_eq!(refused.status, 405);
    assert_eq!(refused.header("allow"), Some("GET, HEAD"));
    let refused = send(&mut client, "POST", "/app.js", ORIGIN, b"");
    assert_eq!(refused.status, 405);
    assert_eq!(refused.header("allow"), Some("GET, HEAD"));

    // A success status ignores the body and keeps the connection.
    let moved = send(
        &mut client,
        "POST",
        "/users",
        "Origin: http://x\r\nContent-Length: 5\r\n",
        b"hello",
    );
    assert_eq!(moved.status, 303);
    assert_eq!(moved.header("location"), Some("/users/7"));
    assert_eq!(get(&mut client, "/users/7").body, b"7");

    // Two requests sent together are answered in order.
    client
        .get_mut()
        .write_all(
            b"GET /large HTTP/1.1\r\nHost: x\r\n\r\nGET /users/2 HTTP/1.1\r\nHost: x\r\n\r\n",
        )
        .unwrap();
    assert_eq!(response(&mut client, false).body.len(), 20000);
    assert_eq!(response(&mut client, false).body, b"2");

    drop(client);
    let summary = server.finish();
    assert_eq!(counter(&summary, "requests"), 23);
    assert_eq!(counter(&summary, "failed"), 0);
    assert_eq!(counter(&summary, "heaps"), 0);
}

#[test]
fn assets_match_their_exact_path_only() {
    let server = Server::start(SITE, &[]);
    let mut client = server.connect();
    for path in [
        "/App.js",
        "/app.js/",
        "//app.js",
        "/app%2Ejs%00",
        "/x/..%2Fapp.js",
        "/app.jsx",
        "/app.j",
    ] {
        assert_eq!(get(&mut client, path).status, 404, "{path}");
    }
    assert_eq!(get(&mut client, "/app.js?v=2").status, 200);
}

fn post(client: &mut Client, path: &str, extra: &str, body: &[u8]) -> Reply {
    let fields = format!("{ORIGIN}{extra}Content-Length: {}\r\n", body.len());
    send(client, "POST", path, &fields, body)
}

const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\n";

#[test]
fn a_site_reads_small_bodies_and_forms() {
    let server = Server::start(SITE, &[]);
    let mut client = server.connect();
    for size in [0, 1, 5000, 10000] {
        let body = vec![b'q'; size];
        assert_eq!(post(&mut client, "/echo", "", &body).body, body);
    }
    // Chunked, across the output queue, then a second request at once.
    let chunked = format!(
        "POST /echo HTTP/1.1\r\nHost: x\r\n{ORIGIN}Transfer-Encoding: chunked\r\n\r\n\
         3\r\nabc\r\n2\r\nde\r\n0\r\n\r\nGET /users/9 HTTP/1.1\r\nHost: x\r\n\r\n"
    );
    client.get_mut().write_all(chunked.as_bytes()).unwrap();
    assert_eq!(response(&mut client, false).body, b"abcde");
    assert_eq!(response(&mut client, false).body, b"9");
    // The body of one request never reaches the next.
    assert_eq!(get(&mut client, "/echo").body, b"");

    for (kind, body, status, answer) in [
        (FORM, "name=J%C3%BCrgen+K&name=x", 200, "Jürgen K"),
        (
            "Content-Type: Application/X-WWW-Form-Urlencoded ; charset=utf-8\r\n",
            "a=1&name=n",
            200,
            "n",
        ),
        (FORM, "name", 200, ""),
        (FORM, "other=1", 200, "no name"),
        (FORM, "", 200, "no name"),
        (FORM, "a=1&b=2&c=3", 200, "no name"),
        (FORM, "a=1&b=2&c=3&d=4", 413, "bad form"),
        (FORM, "name=%zz", 400, "bad form"),
        (FORM, "name=%ff", 400, "bad form"),
        (
            "Content-Type: application/json\r\n",
            "name=n",
            415,
            "bad form",
        ),
        (
            "Content-Type: application/x-www-form-urlencodedx\r\n",
            "name=n",
            415,
            "bad form",
        ),
        ("", "name=n", 415, "bad form"),
    ] {
        let reply = post(&mut client, "/login", kind, body.as_bytes());
        assert_eq!(reply.status, status, "{kind}{body}");
        assert_eq!(String::from_utf8(reply.body).unwrap(), answer, "{body}");
    }
    // A refusal after a complete small body keeps the connection.
    assert_eq!(post(&mut client, "/missing", "", b"abc").status, 404);
    assert_eq!(get(&mut client, "/users/1").status, 200);
}

#[test]
fn a_body_above_the_limit_is_refused_unread() {
    let server = Server::start(SITE, &[]);
    let mut client = server.connect();
    let fields = format!("{ORIGIN}Content-Length: 10001\r\n");
    assert_eq!(send(&mut client, "POST", "/echo", &fields, b"").status, 413);
    closed(&mut client);

    let mut client = server.connect();
    let fields = format!("{ORIGIN}Transfer-Encoding: chunked\r\n");
    let mut body = b"2711\r\n".to_vec();
    body.extend(vec![b'x'; 10001]);
    assert_eq!(
        send(&mut client, "POST", "/echo", &fields, &body).status,
        413
    );
    drop(client);
    assert_eq!(get(&mut server.connect(), "/users/1").status, 200);
}

#[test]
fn methods_that_change_something_need_an_allowed_origin() {
    let server = Server::start(SITE, &[]);
    let mut client = server.connect();
    for (method, origin, status) in [
        ("POST", "Origin: http://x\r\n", 200),
        ("POST", "Origin: https://partner.test\r\n", 200),
        ("PUT", "Origin: http://x\r\n", 200),
        ("POST", "", 403),
        ("PUT", "", 403),
        ("DELETE", "", 403),
        ("post", "", 403),
        ("POST", "Origin: null\r\n", 403),
        ("POST", "Origin: https://evil.test\r\n", 403),
        ("POST", "Origin: http://x\r\nOrigin: http://x\r\n", 403),
        ("GET", "Origin: https://evil.test\r\n", 200),
        ("GET", "", 200),
        ("HEAD", "", 200),
        ("OPTIONS", "", 200),
    ] {
        let reply = send(&mut client, method, "/echo", origin, b"");
        assert_eq!(reply.status, status, "{method} {origin}");
    }
    let fields = "Origin: https://evil.test\r\nContent-Length: 5000\r\n";
    assert_eq!(send(&mut client, "POST", "/echo", fields, b"").status, 403);
    closed(&mut client);
}

#[test]
fn a_failing_site_answers_500_and_closes() {
    let server = Server::start(SITE, &[]);
    let mut client = server.connect();
    assert_eq!(get(&mut client, "/fail").status, 500);
    closed(&mut client);

    // The harness queue is smaller than this head; the default is not.
    let source = format!("{COMMON}\n{SITE}")
        .replace("FIXTURES", &support::tls_fixtures())
        .replace("pending_output = 4096", "pending_output = 65536");
    let server = Server::start_program(&source);
    let mut client = server.connect();
    let cookies = get(&mut client, "/cookie");
    assert_eq!(cookies.status, 204);
    let sent: Vec<_> = cookies
        .headers
        .iter()
        .filter(|(name, _)| name == "Set-Cookie")
        .map(|(_, value)| value.len())
        .collect();
    assert_eq!(sent, [3, 4000]);
}

#[test]
fn a_handler_replies_after_reading_the_body() {
    let server = Server::start(REPLIES, &[]);
    let mut client = server.connect();
    for size in [0, 1, 4096, 30000] {
        let body = vec![b'z'; size];
        let framing = format!("Content-Length: {size}\r\n");
        let reply = send(&mut client, "POST", "/echo", &framing, &body);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, body);
    }
    assert_eq!(get(&mut client, "/other").status, 404);
    assert_eq!(get(&mut client, "/echo").body, b"");
}

#[test]
fn a_header_cannot_inject_a_field() {
    let output = support::run_file_stdout(
        r#"
import std.actor.webapp.page
import std.actor.webapp.reply
from std.actor.http.server import ServerError
from std.http import HttpError

type Fault = AllocError | IoError | ServerError | std.actor.webapp.page.PageError

def refused[T](result: Result[T, ServerError]) -> bool:
    match result:
        case Err(ServerError.Http(HttpError.InvalidHeader)):
            True
        case _:
            False

def main() -> Result[(), Fault]:
    for bad in ["a\r\nX: b", "a\rb", "a\nb", "a\0b", "\u{7f}"]?:
        mut reply = std.actor.webapp.reply.text(200, "x")?
        print(refused(reply.add("X-Test", &bad)), refused(reply.add(&bad, "x")), refused(std.actor.webapp.reply.see_other(&bad)), refused(std.actor.webapp.reply.text(200, "x")?.add("Content-Type", &bad)))?
        print(refused(std.actor.webapp.reply.constant(200, &bad, b"")), refused(std.actor.webapp.reply.method_not_allowed(&bad)))?
        mut shell = std.actor.webapp.page.shell("en")?
        print(shell.set_policy(&bad).is_err())?
    mut reply = std.actor.webapp.reply.empty(200)?
    print(refused(reply.add("", "x")), refused(reply.add("a b", "x")), refused(reply.add("a:", "x")), refused(reply.add("X-Test", "")), refused(reply.add("x_1", "caf\u{e9}\t1")))?
    for name in ["Content-Length", "content-length", "CONNECTION", "Transfer-Encoding", "content-type"]?:
        print(refused(std.actor.webapp.reply.text(200, "x")?.add(&name, "1")))?
    mut typed = std.actor.webapp.reply.empty(200)?
    print(refused(typed.add("content-type", "a/b")), refused(typed.add("Content-Type", "a/b")), refused(typed.add("Content-Types", "a/b")))?
    for url in ["/", "/a?next=//b", "//b", "/\\b", "/\t/b", "https://b", "", "b"]?:
        print(std.actor.webapp.reply.is_local(&url))?
    Ok(())
"#,
    );
    let expected = "True True True True\nTrue True\nTrue\n".repeat(5)
        + "True True True False False\n"
        + "True\nTrue\nTrue\nTrue\nTrue\nFalse True False\n"
        + "True\nTrue\nFalse\nFalse\nFalse\nFalse\nFalse\nFalse";
    assert_eq!(output.trim_end(), expected);
}

#[test]
fn page_limits_and_urls() {
    let output = support::run_file_stdout(
        r#"
import std.actor.webapp.page
import std.bytes
from std.actor.webapp.page import PageError

type Fault = AllocError | IoError | PageError | RangeError | std.bytes.BytesError

def verdict(result: Result[(), PageError]) -> str:
    match result:
        case Ok(_):
            "ok"
        case Err(PageError.InvalidUrl):
            "url"
        case Err(PageError.DuplicateAsset):
            "duplicate"
        case Err(PageError.TooLarge):
            "large"
        case Err(_):
            "other"

def main() -> Result[(), Fault]:
    mut shell = std.actor.webapp.page.shell("e\"n")?
    urls = ["/a.js", "/", "https://x.test/a.js", "//x.test/a.js", "/\\x.test", "a.js", "", "http://x.test/", "https://", "https:///x", "javascript:alert(1)", "/a\tb", "/a b", "/\t/x.test", "data:text/javascript,1"]?
    for url in &urls:
        print(verdict(shell.add_script(url)), verdict(shell.add_style(url)), verdict(shell.add_icon(url)))?
    print(verdict(shell.add_live_script("/live.js", "/live")), verdict(shell.add_live_script("/live.js", "https://x.test/")))?
    mut assets = std.actor.webapp.page.assets()?
    print(verdict(assets.add("/a", b"1")), verdict(assets.add("/a", b"2")), verdict(assets.add("a", b"1")))?
    quoted = std.actor.webapp.page.shell("en")?
    whole = quoted.render("t", "body")?
    exact = quoted.render("t", "body", NonNegative.try_from(whole.len())?)?
    print(exact.len() == whole.len())?
    for limit in range(whole.len()):
        match quoted.render("t", "body", NonNegative.try_from(limit)?):
            case Err(PageError.TooLarge):
                pass
            case _:
                print("limit", limit)?
    mut one = std.actor.webapp.page.shell("e\"n")?
    one.add_script("/a?b=1&c=\"2")?
    one.add_live_script("/live.js", "/live")?
    text = one.render("</title>", "")?.to_text()?
    print(text)?
    one.set_policy("")?
    twin = one.copy()?
    one.add_style("/later.css")?
    print(twin.render("</title>", "")?.to_text()? == text, one.render("</title>", "")?.to_text()? == text)?
    Ok(())
"#,
    );
    let expected = "ok ok ok\nok ok ok\nok ok ok\n".to_string()
        + &"url url url\n".repeat(12)
        + "ok url\nok duplicate url\nTrue\n\
           <!doctype html>\n<html lang=\"e&quot;n\">\n<head>\n<meta charset=\"utf-8\">\n\
           <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
           <title>&lt;/title&gt;</title>\n\
           <script defer src=\"/a?b=1&amp;c=&quot;2\"></script>\n\
           <script defer src=\"/live.js\" data-socket=\"/live\"></script>\n\
           </head>\n<body>\n\n</body>\n</html>\n\nTrue False";
    assert_eq!(output.trim_end(), expected);
}

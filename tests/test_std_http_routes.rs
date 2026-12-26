//! `std.http.routes`, compared with a model written from the rules on its
//! reference page, and held in an actor node.
mod support;

use super::test_std_actor_http_server::{Server, response};
use std::io::Write;

fn segments(text: &str) -> Vec<&str> {
    text[1..].split('/').collect()
}

fn capture(segment: &str) -> bool {
    segment.starts_with('{')
}

/// The captures when `pattern` matches `path`.
fn matched(pattern: &str, path: &str) -> Option<Vec<String>> {
    let (pattern, path) = (segments(pattern), segments(path));
    let mut captures = vec![];
    for (index, segment) in pattern.iter().enumerate() {
        if segment.ends_with("...}") {
            captures.push(path.get(index..).unwrap_or_default().join("/"));
            return Some(captures);
        }
        let piece = path.get(index)?;
        if capture(segment) {
            if piece.is_empty() {
                return None;
            }
            captures.push(piece.to_string());
        } else if piece != segment {
            return None;
        }
    }
    (path.len() == pattern.len()).then_some(captures)
}

fn answer(routes: &[(&str, &str)], method: &str, path: &str) -> String {
    let mut allowed: Vec<&str> = vec![];
    for (index, (accepts, pattern)) in routes.iter().enumerate() {
        if let Some(captures) = matched(pattern, path) {
            if *accepts == "*" || *accepts == method || (method == "HEAD" && *accepts == "GET") {
                return format!("{index} {}", captures.join("|"));
            }
            if !allowed.contains(accepts) {
                allowed.push(accepts);
            }
        }
    }
    if allowed.is_empty() {
        return "none ".into();
    }
    if allowed.contains(&"GET") && !allowed.contains(&"HEAD") {
        allowed.push("HEAD");
    }
    format!("allow {}", allowed.join(", "))
}

const SHOW: &str = r#"import std.http.routes
from std.http.routes import Match, RouteError, Routes

def shown(table: &Routes[i64], method: &strview, path: &strview) -> Result[str, AllocError | RouteError]:
    match table.find(method, path)?:
        case Match.Found(index, captures):
            if *table.route(index) != index:
                return Ok("wrong route")
            joined = "|".join(&captures)?
            Ok(f"{index} {joined}"?)
        case Match.NotFound:
            Ok("none ")
        case Match.MethodNotAllowed(allow):
            Ok(f"allow {allow}"?)
"#;

/// Every table of two routes from a small set, against every short path.
#[test]
fn finds_what_the_rules_say() {
    let choices = [
        ("GET", "/"),
        ("GET", "/a"),
        ("POST", "/a"),
        ("GET", "/a/"),
        ("GET", "/{x}"),
        ("PUT", "/{x}/"),
        ("*", "/a/{x}"),
        ("GET", "/{x}/b"),
        ("POST", "/{x}/{y}"),
        ("GET", "/{x...}"),
        ("HEAD", "/a/{x...}"),
        ("*", "/é/{x}"),
    ];
    let paths = [
        "/", "//", "/a", "/a/", "/a/b", "/a//b", "/b", "/b/", "/ab", "/a/b/", "/a/b/c", "/é/é",
        "/%61", "/A", "/a%2Fb", "/{x}",
    ];
    let methods = ["GET", "HEAD", "POST", "get"];
    let mut expected = String::new();
    // One function per first route: a function has a limited number of slots.
    let mut tables = String::new();
    let mut calls = String::new();
    for (index, first) in choices.into_iter().enumerate() {
        tables +=
            &format!("\ndef table_{index}() -> Result[(), AllocError | RouteError | IoError]:\n");
        calls += &format!("    table_{index}()?\n");
        for second in choices.iter().filter(|second| **second != first) {
            let routes = [first, *second];
            tables += &format!(
                "    ask({:?}, {:?}, {:?}, {:?})?\n",
                first.0, first.1, second.0, second.1
            );
            for method in methods {
                for path in paths {
                    expected += &answer(&routes, method, path);
                    expected += "\n";
                }
            }
        }
        tables += "    Ok(())\n";
    }
    let list = |items: &[&str]| format!("{items:?}");
    let output = support::run_file_stdout(&format!(
        "{SHOW}
def ask(m1: &strview, p1: &strview, m2: &strview, p2: &strview) -> Result[(), AllocError | RouteError | IoError]:
    mut table = std.http.routes.routes[i64]()?
    table.add(m1, p1, 0)?
    table.add(m2, p2, 1)?
    for method in {methods}?:
        for path in {paths}?:
            print(shown(&table, method, path)?)?
    Ok(())
{tables}
def main() -> Result[(), AllocError | RouteError | IoError]:
{calls}    Ok(())
",
        methods = list(&methods),
        paths = list(&paths),
    ));
    for (index, (got, want)) in output.lines().zip(expected.lines()).enumerate() {
        assert_eq!(got.trim_end(), want.trim_end(), "line {index}");
    }
    assert_eq!(
        output.trim_end().lines().count(),
        expected.trim_end().lines().count()
    );
}

#[test]
fn patterns_are_checked_and_captures_decoded() {
    let output = support::run_file_stdout(&format!(
        "{SHOW}{}",
        r#"
def main() -> Result[(), AllocError | RouteError | IoError | std.url.UrlError]:
    mut table = std.http.routes.routes[i64]()?
    for pattern in ["", "a", "/{}", "/{a b}", "/{é}", "/x{y}", "/{y}x", "/{", "/}", "/a?b", "/{a...}/b", "/{...}", "/{{a}}"]?:
        match table.add("GET", pattern, 0):
            case Err(RouteError.InvalidPattern):
                pass
            case _:
                print("accepted", pattern)?
    for method in ["", "G T", "GET ", "**", "G\n"]?:
        print(table.add(method, "/", 0).is_err())?
    table.add("GET", "/u/{id}", 0)?
    print(str.repr(table.add("GET", "/u/{other}", 0))?)?
    table.add("*", "/u/{id}", 1)?
    table.add("PUT", "/u/{id}", 2)?
    # The request target of OPTIONS *.
    print(shown(&table, "OPTIONS", "*")?)?
    table.add("OPTIONS", "/{all...}", 3)?
    print(shown(&table, "OPTIONS", "*")?)?
    print(str.repr(std.http.routes.decode_captures(&["a%20b", "%C3%A9", "%2F", "+", ""]?)?)?)?
    for bad in ["%", "%zz", "%ff"]?:
        print(std.http.routes.decode_captures(&["ok", bad]?).is_err())?
    Ok(())
"#
    ).replace("import std.http.routes\n", "import std.http.routes\nimport std.url\n"));
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(&lines[..5], ["True"; 5]);
    assert!(lines[5].contains("DuplicateRoute"), "{output}");
    assert_eq!(lines[6].trim_end(), "none");
    assert_eq!(lines[7].trim_end(), "3");
    assert_eq!(lines[8], r#"["a b", "é", "/", "+", ""]"#);
    assert_eq!(&lines[9..], ["True"; 3]);
}

#[test]
fn a_connection_actor_holds_a_table() {
    let server = Server::start(
        r#"
import std.http.routes
from std.http.routes import Match, RouteError, Routes

pub class App:
    pub table: Routes[i64]

    pub def handle(self: &mut App, request: Request, response: &mut Response) -> Result[(), AppError | RouteError]:
        match self.table.find(&request.head.method, &request.target.path)?:
            case Match.Found(index, captures):
                response.send_text(200, &f"{index} {captures[0]}"?)?
            case Match.NotFound:
                response.send_text(404, "none")?
            case Match.MethodNotAllowed(allow):
                response.send_text(405, &allow)?
        Ok(())

def factory() -> Result[App, AppError | RouteError]:
    mut table = std.http.routes.routes[i64]()?
    table.add("GET", "/users/{id}", 0)?
    table.add("GET", "/files/{path...}", 0)?
    kept = table.copy()?
    # Not in the copy.
    table.add("GET", "/", 0)?
    Ok(App(kept))

def run(listener: std.net.TcpListener, config: &std.actor.http.server.Config, stop: &CancellationToken) -> std.actor.http.server.Report:
    std.actor.http.server.serve(listener, factory, config, stop).unwrap()
"#,
        &[],
    );
    let mut client = server.connect();
    let mut ask = |line: &str| {
        write!(client.get_mut(), "{line} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let reply = response(&mut client, false);
        (reply.status, String::from_utf8(reply.body).unwrap())
    };
    assert_eq!(ask("GET /users/42"), (200, "0 42".into()));
    assert_eq!(ask("GET /files/a/b"), (200, "1 a/b".into()));
    assert_eq!(ask("POST /users/42"), (405, "GET, HEAD".into()));
    assert_eq!(ask("GET /"), (404, "none".into()));
    server.finish();
}

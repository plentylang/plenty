//! `std.actor.webapp` channels over real sockets, frame by frame as
//! phoenix.js sends and receives them.
mod support;

use super::test_std_actor_http_server::{Reply, Server, response};
use super::test_std_http_websocket::{KEY, masked, read_frame, upgrade};
use std::io::{BufReader, Write};
use std::net::TcpStream;

const FIXTURE: &str = include_str!("fixtures/actor_webapp/channels.plenty");
const ORIGIN: &str = "Origin: http://127.0.0.1\r\n";
const SOCKET: &str = "/socket/websocket?vsn=2.0.0";
const TEXT: u8 = 1;

type Client = BufReader<TcpStream>;

fn start(settings: &[&str]) -> Server {
    let lines = settings.join("\n    ");
    Server::start_program(&FIXTURE.replace("# SETTINGS", &lines))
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
    let mut client = server.connect();
    client
        .get_mut()
        .write_all(upgrade(SOCKET, KEY, ORIGIN).as_bytes())
        .unwrap();
    // A 101 has no body, as an answer to HEAD has none.
    assert_eq!(response(&mut client, true).status, 101);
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

#[test]
fn a_client_joins_and_receives_replies() {
    let server = start(&["settings.allow_anonymous(\"room:\").unwrap()"]);
    let mut client = connect(&server);
    say(&mut client, r#"["1","2","room:a","phx_join",{}]"#);
    let joined = r#"["1","2","room:a","phx_reply",{"status":"ok","response":{}}]"#;
    assert_eq!(hear(&mut client), joined);
    assert_eq!(hear(&mut client), r#"["1",null,"room:a","welcome",{}]"#);
    say(&mut client, r#"["1","3","room:a","echo",{"n":[1,"é"]}]"#);
    assert_eq!(
        hear(&mut client),
        r#"["1","3","room:a","phx_reply",{"status":"ok","response":{"n":[1,"é"]}}]"#
    );
    // Pages are served beside the socket, by the same value.
    assert_eq!(server.ask("/").body, b"a page\n");
    let summary = server.finish();
    assert!(summary.contains("trapped 0"), "{summary}");
}

#[test]
fn another_site_cannot_open_the_socket() {
    let server = start(&[]);
    for origin in ["", "Origin: http://evil.example\r\n", "Origin: null\r\n"] {
        assert_eq!(handshake(&server, SOCKET, origin).1.status, 403, "{origin}");
    }
    server.finish();
}

//! `std.actor.pubsub`: shards and clients on one stage, and between WebSocket
//! connections of a server on one thread and on several.
mod support;

use super::test_std_actor_http_server::{Server, WAIT, response};
use super::test_std_http_websocket::{KEY, masked, read_frame, upgrade};
use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::net::TcpStream;
use std::process::Command;
use std::time::{Duration, Instant};

const SERVED: &str = include_str!("fixtures/actor_http/pubsub.plenty");

/// The stage runs only while the program waits, so which mailbox is full is
/// decided by the order of its sends and not by timing.
#[test]
fn topics_reach_subscribers_through_crowding_restarts_and_limits() {
    let output = support::run_file(include_str!("fixtures/actor_pubsub/stage.plenty"));
    let output = support::assert_success(output);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "\
-- order, exclusion, two subscriptions, unsubscribing
a 0 heard 2
a 0 heard 4
a 1 heard 1
a 1 heard 2
b 0 heard 1
b 0 heard 2
b 0 heard 4
(1, 2, 0)
-- a subscriber that has gone
a Seen.Heard(0, 5)
(1, 1, 0)
-- closing while the shard has no room
known at first True
a Seen.Closed
(0, 0, 0)
-- subscribing again after closing
c Seen.Closed
c Seen.Joined(1)
(1, 1, 0)
-- one full subscriber
told True False another True
quick Seen.Heard(0, 1)
quick Seen.Heard(0, 2)
quick Seen.Heard(0, 3)
quick Seen.Heard(0, 4)
quick Seen.Heard(0, 5)
lost some True accounted True True
told True
-- publishing to a full shard
speaker Seen.Unsaid(7)
quick Seen.Heard(0, 8)
-- subscribing to a full shard
speaker Seen.Joined(0)
delayed 1 0
-- subscribing with a full mailbox
full Seen.Joined(0)
full Seen.Missed(0, 2)
(1, 1, 2)
-- unsubscribing while a busy shard still has the request
asked again True
left 1
-- a shard that restarts
a 0 heard 1
topics 3 subscriptions 4
a gaps 4 joined 2
b gaps 2 joined 2
-- what a client knows of a shard without room
silence True
at once True True
without room True
the other shard True
tries True
with room again True
lost nothing True
-- what a client knows of a shard that failed
noticed True
a late answer False
closed True
-- a shard without room for longer than it remembers
forgotten 0
the client still relied on it False
told True
b Seen.Missed(0, 0)
-- a subscriber that restarts
some delayed True
delayed 0
a Seen.Joined(0)
a Seen.Joined(1)
a Seen.Heard(0, 2)
a Seen.Heard(1, 3)
(2, 2, 0)
-- limits
a Seen.Invalid
a Seen.Invalid
a Seen.Joined(0)
a Seen.Joined(1)
a Seen.Refused(2)
a Seen.Refused(3)
a Seen.Invalid
a Seen.Invalid
b Seen.Joined(0)
b Seen.Refused(1)
(2, 3, 0)
c Seen.Joined(0)
c Seen.TooMany
-- many topics over several shards
matched 300 shards used 3
"
    );
}

/// Zero workers is the serial server.
fn each_server(settings: &[(&str, &str)], check: impl Fn(&Server)) {
    for workers in ["0", "3"] {
        let settings = [settings, &[("workers", workers), ("timeout_ms", "9000u32")]].concat();
        let server = Server::start(SERVED, &settings);
        check(&server);
        let summary = server.finish();
        for line in ["protocol_errors 0", "heaps 0"] {
            assert!(summary.lines().any(|found| found == line), "{summary}");
        }
        if workers == "0" {
            assert!(summary.contains("\nfailed 0\n"), "{summary}");
        } else {
            assert!(summary.contains("drained True"), "{summary}");
        }
    }
}

struct Guest(BufReader<TcpStream>);

impl Guest {
    fn new(server: &Server) -> Self {
        let mut client = server.connect();
        client
            .get_mut()
            .write_all(upgrade("/", KEY, "").as_bytes())
            .unwrap();
        assert_eq!(response(&mut client, true).status, 101);
        Self(client)
    }

    /// A connection subscribed to each topic in turn.
    fn joined(server: &Server, topics: &[&str]) -> Self {
        let mut guest = Self::new(server);
        for (index, topic) in topics.iter().enumerate() {
            guest.say(&format!("join {topic}"));
            assert_eq!(guest.hear(), format!("joined {index}"));
        }
        guest
    }

    fn say(&mut self, command: &str) {
        self.0
            .get_mut()
            .write_all(&masked(1, command.as_bytes()))
            .unwrap();
    }

    fn hear(&mut self) -> String {
        let (last, opcode, _, payload) = read_frame(&mut self.0);
        assert!(last && opcode == 1, "opcode {opcode}");
        String::from_utf8(payload).unwrap()
    }

    /// The subscriptions of all shards together.
    fn count(&mut self) -> i64 {
        self.say("count");
        let line = self.hear();
        line.strip_prefix("total ").expect(&line).parse().unwrap()
    }
}

/// What one connection was told, checked as it arrives.
#[derive(Default)]
struct Tally {
    heard: i64,
    missed: i64,
    /// The latest number by subscription and publisher.
    latest: HashMap<(String, String), i64>,
}

impl Tally {
    fn note(&mut self, line: &str) {
        let words: Vec<_> = line.split(' ').collect();
        match words[..] {
            ["heard", topic, publisher, number] => {
                let number = number.parse().unwrap();
                let key = (topic.to_owned(), publisher.to_owned());
                let before = self.latest.insert(key, number).unwrap_or(-1);
                assert!(number > before, "{line} after {before}");
                self.heard += 1;
            }
            ["missed", _, count] => {
                let count: i64 = count.parse().unwrap();
                assert!(count > 0, "{line}");
                self.missed += count;
            }
            _ => panic!("{line}"),
        }
    }
}

#[test]
fn a_connection_can_leave_itself_out() {
    each_server(&[], |server| {
        // Subscription 1 names the topic of subscription 0 again.
        let mut one = Guest::joined(server, &["x", "x"]);
        let mut two = Guest::joined(server, &["x"]);
        one.say("but x first");
        assert_eq!(one.hear(), "heard 1 first 0");
        one.say("raw x second");
        one.say("leave 1");
        assert_eq!(one.hear(), "left True");
        one.say("say x third");
        assert_eq!(one.hear(), "heard 0 third 0");
        for name in ["first", "second", "third"] {
            assert_eq!(two.hear(), format!("heard 0 {name} 0"));
        }
        // Nothing for the subscription that ended can follow.
        one.say("say x last");
        assert_eq!(one.hear(), "heard 0 last 0");
    });
}

#[test]
fn concurrent_publishers_keep_their_order_on_each_topic() {
    const TOPICS: [&str; 5] = ["a", "b", "c", "d", "e"];
    each_server(&[], |server| {
        let subscribers: Vec<_> = (0..3).map(|_| Guest::joined(server, &TOPICS)).collect();
        let mut publishers: Vec<_> = (0..4).map(|_| Guest::new(server)).collect();
        for (name, publisher) in publishers.iter_mut().enumerate() {
            for topic in TOPICS {
                publisher.say(&format!("burst {topic} {name} 100"));
            }
        }
        let mut sent = 0;
        for publisher in &mut publishers {
            for _ in TOPICS {
                let line = publisher.hear();
                sent += line
                    .strip_prefix("sent ")
                    .expect(&line)
                    .parse::<i64>()
                    .unwrap();
            }
        }
        assert!(sent > 0);
        for mut subscriber in subscribers {
            let mut tally = Tally::default();
            while tally.heard + tally.missed < sent {
                tally.note(&subscriber.hear());
            }
            // Neither a repeat nor a miscount.
            subscriber.say("unknown command");
            assert_eq!(subscriber.hear(), "unknown");
            assert_eq!(tally.heard + tally.missed, sent);
        }
    });
}

#[test]
fn a_full_subscriber_misses_messages_that_others_receive() {
    const COUNT: i64 = 60;
    each_server(&[("check_ms", "5000u32")], |server| {
        let mut slow = Guest::joined(server, &["x"]);
        let mut quick = Guest::joined(server, &["x"]);
        slow.say("freeze");
        assert_eq!(slow.hear(), "frozen");
        for number in 0..COUNT {
            quick.say(&format!("say x {number}"));
            assert_eq!(quick.hear(), format!("heard 0 {number} 0"));
        }
        let (mut heard, mut missed, mut last) = (0, 0, -1);
        while heard + missed < COUNT {
            let line = slow.hear();
            let words: Vec<_> = line.split(' ').collect();
            let number: i64 = words[2].parse().unwrap();
            if words[0] == "heard" {
                assert!(number > last, "{line}");
                last = number;
                heard += 1;
            } else {
                assert_eq!(words[0], "missed");
                missed += number;
            }
        }
        assert_eq!(heard + missed, COUNT);
        assert!(missed > 0 && heard > 0, "{heard} {missed}");
        quick.say("say x after");
        assert_eq!(slow.hear(), "heard 0 after 0");
    });
}

#[test]
fn a_client_silent_for_four_checks_is_forgotten_and_returns() {
    // The client is busy for a second, and a check is due every 50 ms.
    each_server(&[("check_ms", "50u32")], |server| {
        let mut slow = Guest::joined(server, &["x"]);
        let mut other = Guest::new(server);
        slow.say("freeze");
        assert_eq!(slow.hear(), "frozen");
        let until = Instant::now() + WAIT;
        while other.count() != 0 {
            assert!(Instant::now() < until, "the client is still known");
            std::thread::sleep(Duration::from_millis(5));
        }
        // It learns that it missed messages, though not how many.
        assert_eq!(slow.hear(), "missed 0 0");
        other.say("say x 1");
        assert_eq!(slow.hear(), "heard 0 1 0");
    });
}

#[test]
fn subscriptions_return_after_every_shard_restarts() {
    const TOPICS: [&str; 6] = ["a", "b", "c", "d", "e", "f"];
    each_server(&[], |server| {
        let mut guests: Vec<_> = (0..3).map(|_| Guest::joined(server, &TOPICS)).collect();
        for round in 0..2 {
            guests[round].say("trap");
            for guest in &mut guests {
                let mut told: Vec<_> = TOPICS.iter().map(|_| guest.hear()).collect();
                told.sort();
                let expected: Vec<_> = (0..TOPICS.len())
                    .map(|index| format!("missed {index} 0"))
                    .collect();
                assert_eq!(told, expected);
            }
            assert_eq!(guests[0].count(), 18);
            for (index, topic) in TOPICS.iter().enumerate() {
                guests[1].say(&format!("say {topic} {round}"));
                for guest in &mut guests {
                    assert_eq!(guest.hear(), format!("heard {index} {round} 0"));
                }
            }
        }
    });
}

#[test]
fn clients_that_close_amid_messages_leave_nothing_behind() {
    each_server(&[], |server| {
        let mut steady = Guest::joined(server, &["x"]);
        let mut publisher = Guest::new(server);
        let mut sent = 0;
        for round in 0..20 {
            let mut leaving: Vec<_> = (0..4).map(|_| Guest::joined(server, &["x", "y"])).collect();
            publisher.say(&format!("burst x {round} 50"));
            // Half vanish, and half close with messages on their way.
            for (index, guest) in leaving.iter_mut().enumerate() {
                if index % 2 == 0 {
                    guest.0.get_mut().write_all(&masked(8, &[3, 232])).unwrap();
                }
            }
            drop(leaving);
            let line = publisher.hear();
            sent += line
                .strip_prefix("sent ")
                .expect(&line)
                .parse::<i64>()
                .unwrap();
        }
        let mut tally = Tally::default();
        while tally.heard + tally.missed < sent {
            tally.note(&steady.hear());
        }
        assert_eq!(tally.heard + tally.missed, sent);
        let until = Instant::now() + WAIT;
        while publisher.count() != 1 {
            assert!(Instant::now() < until, "subscriptions remain");
            std::thread::sleep(Duration::from_millis(5));
        }
        publisher.say("say x end");
        assert_eq!(steady.hear(), "heard 0 end 0");
    });
}

#[test]
fn an_idle_subscription_outlives_many_checks() {
    each_server(&[("check_ms", "100u32")], |server| {
        let mut quiet = Guest::joined(server, &["x"]);
        let mut other = Guest::new(server);
        // The shard would drop a client that stayed silent this long.
        let until = Instant::now() + Duration::from_millis(1000);
        while Instant::now() < until {
            assert_eq!(other.count(), 1);
            std::thread::sleep(Duration::from_millis(5));
        }
        other.say("say x 1");
        assert_eq!(quiet.hear(), "heard 0 1 0");
    });
}

#[test]
fn subscriptions_work_over_tls() {
    each_server(&[("secure", "True")], |server| {
        let output = Command::new("python3")
            .args([
                "-c",
                r#"import socket, ssl, sys
port, ca, key = int(sys.argv[1]), sys.argv[2], sys.argv[3]
ctx = ssl.create_default_context(cafile=ca)
class Guest:
    def __init__(self):
        raw = socket.create_connection(('127.0.0.1', port), timeout=8)
        self.file = ctx.wrap_socket(raw, server_hostname='localhost').makefile('rwb')
        self.file.write((
            'GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n'
            'Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n'
            f'Sec-WebSocket-Key: {key}\r\n\r\n').encode())
        self.file.flush()
        assert b' 101 ' in self.file.readline()
        while self.file.readline() != b'\r\n':
            pass
    def say(self, text):
        self.file.write(bytes([0x81, 0x80 | len(text), 0, 0, 0, 0]) + text.encode())
        self.file.flush()
    def hear(self):
        first, size = self.file.read(2)
        assert first == 0x81
        return self.file.read(size).decode()
guests = [Guest() for _ in range(3)]
for guest in guests:
    guest.say('join x')
    assert guest.hear() == 'joined 0'
guests[0].say('but x 1')
guests[0].say('say x 2')
assert guests[0].hear() == 'heard 0 2 0'
for guest in guests[1:]:
    assert [guest.hear(), guest.hear()] == ['heard 0 1 0', 'heard 0 2 0']
"#,
                &server.port.to_string(),
                &format!("{}/ca.pem", support::tls_fixtures()),
                KEY,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stderr),
            server.errors()
        );
    });
}

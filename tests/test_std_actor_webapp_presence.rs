//! `std.actor.webapp.presence`, judged by what a phoenix.js client then shows.
//! `Client` is a small copy of phoenix.js's `Presence`; `presence_vectors.txt`
//! holds the states of the real class for the same messages.
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

const FIXTURE: &str = include_str!("fixtures/actor_webapp/presence.plenty");
const VECTORS: &str = include_str!("fixtures/actor_webapp/presence_vectors.txt");

/// The end of the JSON value at the start of `text`.
fn value_end(text: &str) -> usize {
    let (mut depth, mut quoted, mut escaped) = (0, false, false);
    for (at, byte) in text.bytes().enumerate() {
        if quoted {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => quoted = false,
                _ => continue,
            }
            if quoted || depth > 0 || byte != b'"' {
                continue;
            }
            return at + 1;
        }
        match byte {
            b'"' => quoted = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' if depth == 0 => return at,
            b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
            b',' | b':' if depth == 0 => return at,
            _ => {}
        }
    }
    text.len()
}

/// The members of a JSON object without spaces, or the items of an array with
/// empty names.
fn members(text: &str) -> Vec<(&str, &str)> {
    let object = text.starts_with('{');
    assert!(object || text.starts_with('['), "{text}");
    let mut rest = &text[1..];
    let mut found = Vec::new();
    while rest.len() > 1 {
        let mut name = "";
        if object {
            let end = value_end(rest);
            name = &rest[..end];
            assert_eq!(&rest[end..=end], ":", "{text}");
            rest = &rest[end + 1..];
        }
        let end = value_end(rest);
        found.push((name, &rest[..end]));
        rest = &rest[end..];
        rest = rest.strip_prefix(',').unwrap_or(rest);
    }
    assert!(rest == "}" || rest == "]", "{text}");
    found
}

/// From key to each entry's phx_ref and whole metadata.
type State = BTreeMap<String, BTreeMap<String, String>>;

fn state(text: &str) -> State {
    let mut state = State::new();
    for (key, presence) in members(text) {
        let fields = members(presence);
        assert_eq!(fields.len(), 1, "{text}");
        assert_eq!(fields[0].0, "\"metas\"", "{text}");
        let mut metas = BTreeMap::new();
        for (_, meta) in members(fields[0].1) {
            let reference = members(meta)
                .into_iter()
                .find(|(name, _)| *name == "\"phx_ref\"")
                .unwrap()
                .1;
            assert!(metas.insert(reference.into(), meta.into()).is_none());
        }
        assert!(!metas.is_empty(), "{text}");
        assert!(state.insert(key.into(), metas).is_none(), "{text}");
    }
    state
}

fn diff(text: &str) -> (State, State) {
    let parts = members(text);
    assert_eq!(parts.len(), 2, "{text}");
    assert_eq!((parts[0].0, parts[1].0), ("\"joins\"", "\"leaves\""));
    (state(parts[0].1), state(parts[1].1))
}

#[derive(Default)]
struct Client {
    joined: u64,
    synced: u64,
    pending: Vec<String>,
    state: State,
}

impl Client {
    fn joined() -> Client {
        Client {
            joined: 1,
            ..Client::default()
        }
    }

    fn receive(&mut self, event: &str, payload: &str) {
        match event {
            "presence_state" => {
                self.synced = self.joined;
                self.state = state(payload);
                for held in std::mem::take(&mut self.pending) {
                    self.apply(&held);
                }
            }
            "presence_diff" if self.synced == 0 || self.synced != self.joined => {
                self.pending.push(payload.into());
            }
            "presence_diff" => self.apply(payload),
            _ => panic!("{event}"),
        }
    }

    fn apply(&mut self, payload: &str) {
        let (joins, leaves) = diff(payload);
        for (key, metas) in joins {
            self.state.entry(key).or_default().extend(metas);
        }
        for (key, metas) in leaves {
            if let Some(current) = self.state.get_mut(&key) {
                current.retain(|reference, _| !metas.contains_key(reference));
                if current.is_empty() {
                    self.state.remove(&key);
                }
            }
        }
    }

    /// Key and metadata without its phx_ref, once for each entry.
    fn shown(&self) -> Vec<(String, String)> {
        let mut shown: Vec<_> = self
            .state
            .iter()
            .flat_map(|(key, metas)| {
                metas.iter().map(move |(reference, meta)| {
                    let own = meta.replacen(&format!("\"phx_ref\":{reference}"), "", 1);
                    (key.replace('"', ""), own.replacen("{,", "{", 1))
                })
            })
            .collect();
        shown.sort();
        shown
    }
}

/// The output lines of each request.
fn run(script: &[String]) -> Vec<Vec<Vec<String>>> {
    static PROGRAM: OnceLock<(tempfile::TempDir, std::path::PathBuf)> = OnceLock::new();
    let (_, program) = PROGRAM.get_or_init(|| support::build_file(FIXTURE));
    let input = script.join("\n") + "\n";
    let output = support::assert_success(support::output_within(
        &mut Command::new(program),
        input.as_bytes(),
        Duration::from_secs(60),
    ));
    let text = String::from_utf8(output.stdout).unwrap();
    let mut replies = vec![Vec::new()];
    for line in text.lines() {
        if line == "." {
            replies.push(Vec::new());
        } else {
            let fields = line.split('\t').map(String::from).collect();
            replies.last_mut().unwrap().push(fields);
        }
    }
    assert!(replies.pop().unwrap().is_empty());
    assert_eq!(replies.len(), script.len());
    replies
}

/// Runs lines whose fields are separated by spaces, and gives the output in
/// the same form, `/` between lines and one string for each request.
fn play(script: &str) -> Vec<String> {
    let lines: Vec<String> = script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| line.replace(' ', "\t"))
        .collect();
    run(&lines)
        .into_iter()
        .map(|reply| {
            let lines: Vec<String> = reply.iter().map(|line| line.join(" ")).collect();
            lines.join("/")
        })
        .collect()
}

/// What a client shows after the topic's broadcasts among `replies`.
fn follow(client: &mut Client, replies: &[String]) -> Vec<(String, String)> {
    for line in replies.iter().flat_map(|reply| reply.split('/')) {
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "broadcast" => client.receive(fields[2], fields[3]),
            "push" => client.receive(fields[3], fields[4]),
            _ => {}
        }
    }
    client.shown()
}

fn shows(entries: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut entries: Vec<_> = entries
        .iter()
        .map(|(key, meta)| (key.to_string(), meta.to_string()))
        .collect();
    entries.sort();
    entries
}

#[test]
fn the_client_model_agrees_with_phoenix_js() {
    let mut client = Client::default();
    let mut states = 0;
    for line in VECTORS.lines() {
        match line.split_once('\t') {
            None if line == "client" => client = Client::default(),
            None => {
                assert_eq!(line, "join");
                client.joined += 1;
            }
            Some(("state", expected)) => {
                assert_eq!(client.state, state(expected), "{line}");
                states += 1;
            }
            Some((event, payload)) => client.receive(event, payload),
        }
    }
    assert!(states > 100, "{states}");
}

#[test]
fn one_user_with_several_connections_leaves_with_the_last() {
    let replies = play(
        "watch 0 1 room
         track 0 1 room ann {\"on\":\"phone\"}
         track 1 1 room ann {\"on\":\"desk\"}
         track 1 2 room ann {\"on\":\"desk\"}
         tick 100
         gone 0
         tick 100
         leave 1 1 room
         tick 100
         untrack 1 2 room ann
         tick 100
         tick 100",
    );
    let mut client = Client::joined();
    let desk = ("ann", "{\"on\":\"desk\"}");
    let phone = ("ann", "{\"on\":\"phone\"}");
    assert_eq!(
        follow(&mut client, &replies[..5]),
        shows(&[phone, desk, desk])
    );
    assert_eq!(follow(&mut client, &replies[5..7]), shows(&[desk, desk]));
    assert_eq!(follow(&mut client, &replies[7..9]), shows(&[desk]));
    assert_eq!(follow(&mut client, &replies[9..11]), shows(&[]));
    assert_eq!(replies[11], "", "nothing changed");
}

#[test]
fn a_lease_ends_unless_renewed_in_time() {
    let mut script = String::from("watch 0 1 room\ntrack 0 1 room ann {}\ntrack 1 1 room bob {}\n");
    for _ in 0..9 {
        script += "tick 3000\n";
    }
    // 27 of 30 seconds have passed.
    script += "renew 1 1 room bob {}\ntick 2999\ntick 1\ntick 3000\n";
    // Ann's renewal was on its way when her lease ended.
    script += "renew 0 1 room ann {}\ntick 100\n";
    // Expired and renewed before the next tick could tell anybody.
    let replies = play(&script);
    let mut client = Client::joined();
    let (ann, bob) = (("ann", "{}"), ("bob", "{}"));
    assert_eq!(follow(&mut client, &replies[..14]), shows(&[ann, bob]));
    assert_eq!(follow(&mut client, &replies[14..16]), shows(&[bob]));
    assert_eq!(follow(&mut client, &replies[16..]), shows(&[ann, bob]));
}

#[test]
fn a_long_pause_does_not_end_leases() {
    let replies = play(
        "watch 0 1 room
         track 0 1 room ann {}
         tick 100
         tick 3600000
         count",
    );
    assert_eq!(replies[3], "");
    assert_eq!(replies[4], "count 1 1");
}

#[test]
fn untrack_and_track_again_before_a_tick_is_silent() {
    let replies = play(
        "track 0 1 room ann {\"n\":1}
         tick 100
         untrack 0 1 room ann
         track 0 1 room ann {\"n\":1}
         tick 100
         untrack 0 1 room ann
         tick 100
         track 0 1 room ann {\"n\":1}
         tick 100
         track 0 1 room bob {}
         untrack 0 1 room bob
         tick 100
         count",
    );
    assert_eq!(replies[4], "");
    let joined = replies[2 - 1].clone();
    assert!(replies[6].contains("\"joins\":{},"), "{}", replies[6]);
    assert_eq!(replies[8], joined, "the same entry has the same phx_ref");
    assert_eq!(replies[11], "", "bob was never announced");
    assert_eq!(replies[12], "count 1 1");
}

#[test]
fn new_metadata_replaces_the_old_in_one_message() {
    let replies = play(
        "watch 0 1 room
         track 0 1 room ann {\"n\":1}
         tick 100
         track 0 1 room ann {\"n\":2}
         track 0 1 room ann {\"n\":3}
         watch 0 2 room
         tick 100
         track 0 1 room ann { \"n\":3}",
    );
    let mut client = Client::joined();
    follow(&mut client, &replies[..3]);
    let (joins, leaves) = diff(replies[6].split(' ').nth(3).unwrap());
    assert_eq!((joins.len(), leaves.len()), (1, 1));
    let after = shows(&[("ann", "{\"n\":3}")]);
    assert_eq!(follow(&mut client, &replies[6..]), after);
    // A client that joins between a change and its diff also gets there.
    let mut second = Client::joined();
    assert_eq!(
        follow(&mut second, &replies[5..6]),
        shows(&[("ann", "{\"n\":1}")])
    );
    assert_eq!(follow(&mut second, &replies[6..]), after);
}

#[test]
fn a_restarted_service_rebuilds_without_false_changes() {
    let mut script = String::from(
        "watch 0 1 room
         watch 0 2 empty
         track 0 1 room ann {}
         track 1 1 room bob {}
         track 2 1 empty eve {}
         tick 100
         restart
         keep 0 1 room
         keep 0 2 empty
         renew 0 1 room ann {}
         tick 3000
         renew 1 1 room bob {}
         track 3 1 room new {}
         tick 3000
         tick 3000
         tick 3000\n",
    );
    script += "tick 3000\nkeep 0 1 room\nkeep 0 2 empty\ntick 3000\ncount\n";
    let replies = play(&script);
    let room = |replies: &[String]| -> Vec<String> {
        let lines = replies.iter().flat_map(|reply| reply.split('/'));
        lines
            .filter(|line| line.starts_with("broadcast room"))
            .map(String::from)
            .collect()
    };
    let mut client = Client::joined();
    let (ann, bob, new) = (("ann", "{}"), ("bob", "{}"), ("new", "{}"));
    let first = room(&replies[..6]);
    client.receive("presence_state", "{}");
    assert_eq!(follow(&mut client, &first), shows(&[ann, bob]));
    let before = client.state.clone();
    let after = room(&replies[6..]);
    // One join, then the state that ends the start.
    assert_eq!(after.len(), 2, "{after:?}");
    let (joins, leaves) = diff(after[0].split(' ').nth(3).unwrap());
    assert_eq!((joins.len(), leaves.len()), (1, 0));
    assert!(joins.contains_key("\"new\""));
    assert!(after[1].starts_with("broadcast room presence_state"));
    assert_eq!(follow(&mut client, &after), shows(&[ann, bob, new]));
    for (key, metas) in before {
        assert_eq!(client.state[&key], metas);
    }
    // Eve died with the service. Only `keep` knows that her topic has clients.
    let kept = replies.len() - 4;
    assert_eq!(replies[kept], "", "the room's state was broadcast");
    assert_eq!(replies[kept + 1], "push 0 2 presence_state {}");
    assert_eq!(replies.last().unwrap(), "count 1 3");
}

#[test]
fn watched_topics_without_presences_take_no_room() {
    let keep = "keep 0 1 a\nkeep 0 2 b\nkeep 0 3 c\n";
    let grace = "tick 3000\n".repeat(5);
    let replies = play(&format!(
        "limits 1 3 200 300 100\n{keep}track 1 1 d ann {{}}\n{grace}{keep}count"
    ));
    assert!(replies[..5].iter().all(String::is_empty), "{replies:?}");
    for (at, topic) in [(10, 1), (11, 2), (12, 3)] {
        assert_eq!(replies[at], format!("push 0 {topic} presence_state {{}}"));
    }
    assert_eq!(replies[13], "count 1 1");
}

#[test]
fn a_topic_that_returns_after_a_restart_replaces_what_clients_show() {
    let grace = "tick 3000\n".repeat(5);
    let replies = play(&format!(
        "watch 0 1 room
         track 1 1 room eve {{}}
         tick 100
         restart
         {grace}track 2 1 room ann {{}}
         tick 100
         keep 0 1 room"
    ));
    let mut client = Client::joined();
    assert_eq!(follow(&mut client, &replies[..3]), shows(&[("eve", "{}")]));
    // Ann came before the client's renewal could ask.
    assert_eq!(follow(&mut client, &replies[3..]), shows(&[("ann", "{}")]));
}

#[test]
fn clients_are_corrected_only_for_a_while_after_a_start() {
    let ticks = "tick 3000\n".repeat(14);
    let replies = play(&format!("{ticks}keep 0 1 room\ntick 3000\nkeep 0 1 room"));
    assert_eq!(replies[14], "push 0 1 presence_state {}");
    assert_eq!(replies[16], "");
}

#[test]
fn a_lost_broadcast_is_followed_by_the_whole_state() {
    let replies = play(
        "watch 0 1 room
         track 0 1 room ann {}
         tick 100
         gone 0
         lossy 100
         lossy 100
         tick 100
         tick 100
         restart
         tick 3000
         count",
    );
    let mut client = Client::joined();
    assert_eq!(follow(&mut client, &replies[..3]), shows(&[("ann", "{}")]));
    // Once for each tick, although every attempt fails.
    assert_eq!(replies[4], "lost room");
    assert_eq!(replies[5], "lost room");
    assert_eq!(replies[6], "broadcast room presence_state {}");
    assert_eq!(replies[7], "");
    assert_eq!(follow(&mut client, &replies[6..]), shows(&[]));
}

#[test]
fn limits_refuse_with_a_reason_and_keep_what_was_there() {
    // Two topics, three entries, 200 bytes a topic, 300 in all, metadata of
    // 100 bytes.
    let long = format!("{{\"a\":\"{}\"}}", "x".repeat(60));
    let replies = play(&format!(
        "limits 2 3 200 300 100
         track 0 1 a k1 {{}}
         track 0 1 a k2 {{}}
         track 0 1 a k3 {{}}
         track 0 1 a k4 {{}}
         tick 100
         track 0 1 a k1 {long}
         untrack 0 1 a k3
         track 0 1 a k4 {{}}
         tick 100
         track 0 1 b k1 {long}
         track 0 1 b k2 {{}}
         track 0 1 b k3 {long}
         track 0 1 c k1 {{}}
         tick 100
         count"
    ));
    assert_eq!(replies[4], "refused 0 1 a k4 topic", "a fourth entry");
    // 3 * (4 + 38 + 16) + 60 + 7 exceeds 200 bytes.
    assert_eq!(replies[6], "refused 0 1 a k1 topic");
    assert_eq!(replies[8], "", "an entry that left makes room at once");
    let mut client = Client::joined();
    client.receive("presence_state", "{}");
    let shown = follow(&mut client, &replies[..10]);
    assert_eq!(shown, shows(&[("k1", "{}"), ("k2", "{}"), ("k4", "{}")]));
    assert_eq!(replies[10], "", "174 and 126 bytes are exactly 300");
    assert_eq!(replies[11], "refused 0 1 b k2 service");
    assert_eq!(replies[12], "refused 0 1 b k3 topic");
    assert_eq!(replies[13], "refused 0 1 c k1 service", "a third topic");
    assert_eq!(replies[15], "count 2 4");
}

#[test]
fn a_refused_update_renews_the_lease() {
    let long = format!("{{\"a\":\"{}\"}}", "x".repeat(60));
    let mut script = String::from("limits 1 1 100 100 100\ntrack 0 1 a k {}\n");
    for _ in 0..12 {
        script += &format!("track 0 1 a k {long}\ntick 3000\n");
    }
    let replies = play(&(script + "count"));
    assert_eq!(replies[2], "refused 0 1 a k topic");
    assert_eq!(replies.last().unwrap(), "count 1 1");
}

#[test]
fn invalid_presences_are_errors_of_the_caller() {
    let key = "k".repeat(256);
    let topic = "t".repeat(1024);
    let deep = format!("{{\"a\":{}{}}}", "[".repeat(40), "]".repeat(40));
    let fits = format!("{{\"a\":\"{}\"}}", "x".repeat(1024 - 8));
    let error = |name: &str| format!("error std.actor.webapp.presence.PresenceError.{name}");
    let cases = [
        (format!("track 0 1 t {key} {{}}"), String::new()),
        (format!("track 0 1 t {key}k {{}}"), error("InvalidKey")),
        (format!("track 0 1 {topic} k {{}}"), String::new()),
        (format!("track 0 1 {topic}t k {{}}"), error("InvalidTopic")),
        (format!("track 0 1 t k {fits}"), String::new()),
        (format!("track 0 1 t k {fits} "), error("MetaTooLarge")),
        (format!("track 0 1 t k {deep}"), error("InvalidMeta")),
        ("track 0 1 t k []".into(), error("InvalidMeta")),
        ("track 0 1 t k {".into(), error("InvalidMeta")),
        (
            "track 0 1 t k {\"a\":1,\"a\":2}".into(),
            error("InvalidMeta"),
        ),
        ("track 0 1 t k {\"phx_ref\":1}".into(), error("InvalidMeta")),
        (
            "track 0 1 t k {\"phx_ref_prev\":1}".into(),
            error("InvalidMeta"),
        ),
        (
            "track 0 1 t k {\"a\":{\"phx_ref\":1}}".into(),
            String::new(),
        ),
    ];
    let script: Vec<String> = cases
        .iter()
        .map(|(line, _)| match line.strip_suffix(' ') {
            // One space inside the metadata, over the limit.
            Some(line) => line.replace(' ', "\t").replace(":\"x", ": \"x"),
            None => line.replace(' ', "\t"),
        })
        .collect();
    for (reply, (line, expected)) in run(&script).iter().zip(&cases) {
        let lines: Vec<String> = reply.iter().map(|line| line.join(" ")).collect();
        assert_eq!(lines.join("/"), *expected, "{line}");
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) % limit
    }
}

type Slot = (String, u64, u64, String);

const METAS: [&str; 4] = [
    "{}",
    "{\"n\":1}",
    "{\"s\":\"a\\\"]}\"}",
    "{\"list\":[1,{\"x\":2}]}",
];
const GRACE_TICKS: u64 = 5;

/// What the connections do. After a restart they renew everything within the
/// grace period, as the framework does.
fn random_script(random: &mut Random, limits: &str) -> Vec<String> {
    let mut script = vec![limits.replace(' ', "\t")];
    let mut tracked: BTreeMap<Slot, &str> = BTreeMap::new();
    let topics = ["a", "b"];
    for _ in 0..300 {
        let slot = (
            topics[random.below(2) as usize].to_string(),
            random.below(4),
            random.below(2),
            format!("k{}", random.below(3)),
        );
        let (topic, owner, channel, key) = &slot;
        match random.below(24) {
            0..=6 => {
                let meta = METAS[random.below(4) as usize];
                script.push(format!("track\t{owner}\t{channel}\t{topic}\t{key}\t{meta}"));
                tracked.insert(slot, meta);
            }
            7..=10 => {
                if let Some(meta) = tracked.get(&slot) {
                    script.push(format!("renew\t{owner}\t{channel}\t{topic}\t{key}\t{meta}"));
                }
            }
            11 | 12 => {
                script.push(format!("untrack\t{owner}\t{channel}\t{topic}\t{key}"));
                tracked.remove(&slot);
            }
            13 => {
                script.push(format!("leave\t{owner}\t{channel}\t{topic}"));
                tracked
                    .retain(|other, _| (&other.0, other.1, other.2) != (topic, *owner, *channel));
            }
            14 => {
                script.push(format!("gone\t{owner}"));
                tracked.retain(|other, _| other.1 != *owner);
            }
            15 | 16 => script.push(format!("watch\t{owner}\t{channel}\t{topic}")),
            17 if random.below(4) == 0 => {
                script.push("restart".into());
                let mut left: Vec<_> = tracked.iter().collect();
                for tick in 1..=GRACE_TICKS {
                    while !left.is_empty() && (tick == GRACE_TICKS || random.below(5) > 0) {
                        let at = random.below(left.len() as u64) as usize;
                        let ((topic, owner, channel, key), meta) = left.swap_remove(at);
                        script.push(format!("renew\t{owner}\t{channel}\t{topic}\t{key}\t{meta}"));
                    }
                    script.push("tick\t3000".into());
                }
                script.extend(topics.map(|topic| format!("keep\t0\t0\t{topic}")));
            }
            17..=20 => script.push("tick\t0".into()),
            _ => script.push("tick\t3000".into()),
        }
    }
    script
}

/// Replays a script, with a model of who is present and a client for every
/// `watch`. A lease ends at the tenth tick of 3 seconds.
fn check(script: &[String], topic_bytes: usize) {
    let mut present: BTreeMap<Slot, (String, u64)> = BTreeMap::new();
    let mut clients: Vec<(String, Client)> = Vec::new();
    let mut heard: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let (mut now, mut settled) = (0, 0);
    for (step, (line, reply)) in script.iter().zip(run(script)).enumerate() {
        let part: Vec<&str> = line.split('\t').collect();
        let number = |at: usize| part[at].parse::<u64>().unwrap();
        let context = || {
            format!(
                "step {step} {line}: {reply:?}\n{}",
                script[..=step].join("\n")
            )
        };
        for fields in &reply {
            let payload = fields.last().unwrap();
            assert!(payload.len() <= topic_bytes, "{}", context());
            match fields[0].as_str() {
                // Every client of the topic asks and is told.
                "push" if part[0] == "keep" => {
                    for (topic, client) in &mut clients {
                        if topic == part[3] {
                            client.receive(&fields[3], payload);
                        }
                    }
                }
                "push" => {
                    // One client that joined now, and one that joined some
                    // broadcasts ago and has held them since.
                    let past = heard.entry(part[3].into()).or_default();
                    for start in [past.len(), past.len().saturating_sub(5)] {
                        let mut client = Client::joined();
                        for (event, payload) in &past[start..] {
                            client.receive(event, payload);
                        }
                        client.receive(&fields[3], payload);
                        clients.push((part[3].into(), client));
                    }
                }
                "broadcast" => {
                    if fields[2] == "presence_diff" {
                        let (joins, leaves) = diff(payload);
                        assert!(!joins.is_empty() || !leaves.is_empty(), "{}", context());
                    }
                    let past = heard.entry(fields[1].clone()).or_default();
                    past.push((fields[2].clone(), payload.clone()));
                    for (topic, client) in &mut clients {
                        if *topic == fields[1] {
                            client.receive(&fields[2], payload);
                        }
                    }
                }
                "refused" => {}
                _ => panic!("{}", context()),
            }
        }
        match part[0] {
            "track" | "renew" => {
                let slot = (part[3].into(), number(1), number(2), part[4].into());
                if reply.is_empty() {
                    present.insert(slot, (part[5].into(), now + 30000));
                } else if let Some(entry) = present.get_mut(&slot) {
                    entry.1 = now + 30000;
                }
            }
            // By now a client that joined before the restart has its state,
            // because it repeats an unanswered `watch` within seconds.
            "keep" => {
                heard.remove(part[3]);
            }
            "untrack" => {
                present.remove(&(part[3].into(), number(1), number(2), part[4].into()));
            }
            "leave" => present.retain(|slot, _| {
                (slot.0.as_str(), slot.1, slot.2) != (part[3], number(1), number(2))
            }),
            "gone" => present.retain(|slot, _| slot.1 != number(1)),
            "restart" => {
                present.clear();
                // Corrected by the `keep` after the last tick of the start.
                settled = now + 15001;
            }
            "tick" => {
                now += number(1);
                if number(1) > 0 {
                    present.retain(|_, (_, expires)| *expires > now);
                }
                // Before that, clients may show what a restart has lost.
                if now >= settled {
                    for (topic, client) in &clients {
                        let mut expected: Vec<_> = present
                            .iter()
                            .filter(|(slot, _)| slot.0 == *topic)
                            .map(|(slot, (meta, _))| (slot.3.clone(), meta.clone()))
                            .collect();
                        expected.sort();
                        assert_eq!(client.shown(), expected, "{}", context());
                    }
                }
            }
            _ => {}
        }
    }
}

#[test]
fn random_sequences_show_every_client_who_is_present() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for _ in 0..60 {
        let script = random_script(&mut random, "limits 10 100 49152 1000000 1024");
        check(&script, 49152);
    }
}

#[test]
fn random_sequences_stay_within_tight_limits() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    for round in 0..120 {
        let topics = 1 + round % 2;
        let script = random_script(&mut random, &format!("limits {topics} 6 320 500 1024"));
        check(&script, 320);
    }
}

#[test]
fn a_restart_never_shows_survivors_as_leaving() {
    let mut random = Random(77);
    for _ in 0..20 {
        let mut script = vec!["limits\t10\t100\t49152\t1000000\t1024".to_string()];
        let mut lines = Vec::new();
        for owner in 0..8 {
            let meta = METAS[random.below(4) as usize];
            lines.push(format!("{owner}\t1\ta\tk{}\t{meta}", random.below(4)));
        }
        script.push("watch\t0\t1\ta".into());
        script.extend(lines.iter().map(|line| format!("track\t{line}")));
        script.push("tick\t100".into());
        script.push("restart".into());
        let restart = script.len();
        for tick in 0..6 {
            while !lines.is_empty() && (tick == 4 || random.below(3) > 0) {
                let line = lines.swap_remove(random.below(lines.len() as u64) as usize);
                script.push(format!("renew\t{line}"));
            }
            script.push("tick\t3000".into());
        }
        let mut client = Client::joined();
        let mut before = BTreeSet::new();
        for (step, reply) in run(&script).iter().enumerate() {
            for fields in reply {
                let at = fields.len() - 2;
                client.receive(&fields[at], &fields[at + 1]);
                if step >= restart {
                    assert_eq!(fields[at], "presence_state", "{fields:?}");
                }
            }
            if step == restart {
                before = client
                    .state
                    .values()
                    .flat_map(|m| m.keys().cloned())
                    .collect();
                assert_eq!(before.len(), 8);
            } else if step > restart {
                let now: BTreeSet<_> = client
                    .state
                    .values()
                    .flat_map(|m| m.keys().cloned())
                    .collect();
                assert_eq!(now, before);
            }
        }
    }
}

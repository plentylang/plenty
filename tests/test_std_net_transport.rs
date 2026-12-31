//! `std.net.transport`: one byte stream over TCP and TLS for protocol clients.
//! Certificates come from `tests/fixtures/tls`; nothing leaves 127.0.0.1.
mod support;

/// Each fixture names its certificates as `"CA_PEM"`, `"LEAF_PEM"` and
/// `"LEAF_KEY"`.
fn output(source: &str) -> String {
    let mut source = source.to_owned();
    for (name, file) in [
        ("CA_PEM", "ca.pem"),
        ("LEAF_PEM", "leaf.pem"),
        ("LEAF_KEY", "leaf.key"),
    ] {
        let pem = std::fs::read_to_string(format!("{}/{file}", support::tls_fixtures())).unwrap();
        source = source.replace(
            &format!("\"{name}\""),
            &format!("\"{}\"", pem.replace('\n', "\\n")),
        );
    }
    let (_dir, executable) = support::build_file(&source);
    let output = support::output_within(
        &mut std::process::Command::new(executable),
        b"",
        std::time::Duration::from_secs(120),
    );
    String::from_utf8(support::assert_success(output).stdout)
        .unwrap()
        .replace("std.net.transport.TransportError.", "")
}

#[test]
fn one_client_runs_over_each_stream_from_a_thread_and_from_actors() {
    let output = output(include_str!("fixtures/transport/shared.plenty"));
    // Stream kind (TCP, TLS, upgraded TCP), then caller (main, serial actor,
    // parallel actor); finally, the number of actor heaps left.
    let mut expected = String::new();
    for mode in 0..3 {
        for caller in 0..3 {
            expected.push_str(&format!("{mode} {caller} True\n"));
        }
    }
    assert_eq!(output, expected + "0\n");
}

/// Each line names the step, its error, the error of the next write and
/// whether the stream still claims to be encrypted.
#[test]
fn failures_are_reported_once_and_end_the_transport() {
    assert_eq!(
        output(include_str!("fixtures/transport/failures.plenty")),
        "NoTlsConfig\n\
         Net(std.net.NetError.TimedOut)\n\
         Net(std.net.NetError.Cancelled)\n\
         Net(std.net.NetError.Refused)\n\
         Net(std.net.NetError.TimedOut)\n\
         Step.Handshake Net(std.net.NetError.TimedOut) Closed False False\n\
         Step.Handshake Net(std.net.NetError.Cancelled) Closed False False\n\
         Step.Handshake Tls(std.tls.TlsError.Truncated) Closed False False\n\
         Step.Handshake lost Closed False False\n\
         Step.Read Net(std.net.NetError.TimedOut) Closed False False\n\
         Step.Read Net(std.net.NetError.Cancelled) Closed False False\n\
         Step.Read Closed Closed False False\n\
         Step.Read lost Closed False False\n\
         Step.Write Net(std.net.NetError.TimedOut) Closed False False\n\
         Step.Write Net(std.net.NetError.Cancelled) Closed False False\n\
         Step.Write lost Closed False False\n\
         Step.Write lost Closed False False\n\
         Unread 1\n\
         2\n\
         Net(std.net.NetError.Cancelled) 0\n\
         Closed\n\
         Closed\n\
         Closed 0\n\
         received 0\n\
         True\n\
         TooLarge\n\
         TooLarge\n\
         TooLarge 16384\n\
         3616\n"
    );
}

#[test]
fn consuming_more_than_is_pending_traps() {
    support::assert_file_traps(
        r#"import std.net.transport
from std.net import listen, loopback_v4
from std.sync import CancellationToken
from std.time import deadline_after, monotonic_now, seconds

def main() -> ():
    listener = listen(&loopback_v4(0u16), 1).unwrap()
    deadline = deadline_after(&monotonic_now(), &seconds(10)).unwrap()
    port = listener.local_address().unwrap().port
    mut wire = std.net.transport.connect("127.0.0.1", port, Nothing, &deadline, &CancellationToken().unwrap()).unwrap()
    wire.consume(1)
"#,
        "consume: count is outside 0..=pending",
    );
}

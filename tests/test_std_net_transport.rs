//! `std.net.transport`: one byte stream over TCP and TLS for protocol clients.
//! Certificates come from `tests/fixtures/tls`; nothing leaves 127.0.0.1.
mod support;

/// Each fixture names its certificates as `"CA_PEM"`, `"LEAF_PEM"` and
/// `"LEAF_KEY"`.
fn output(source: &str) -> String {
    let (_dir, executable) = support::build_file(&with_certificates(source));
    run(&executable, &[])
}

fn with_certificates(source: &str) -> String {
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
    source
}

fn run(executable: &std::path::Path, arguments: &[String]) -> String {
    let output = support::output_within(
        std::process::Command::new(executable).args(arguments),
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

/// `TransportState` applies the order of checks itself, so a carrier that looks
/// at the token first, or allocates first, cannot change it.
#[test]
fn a_carrier_cannot_change_the_order_of_checks() {
    assert_eq!(
        output(include_str!("fixtures/transport/carrier.plenty")),
        "empty write ok, calls 0 ended 0 open True\n\
         write Net(std.net.NetError.Cancelled), calls 1 ended 1 open False\n\
         empty write Closed, calls 1 ended 2 open False\n\
         start_tls Net(std.net.NetError.Cancelled), calls 0 ended 1 open False\n\
         stream Net(std.net.NetError.Cancelled) Closed\n\
         lease Net(std.net.NetError.Cancelled) lent 1 Closed lent 0\n\
         lent 0\n"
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

/// Random calls on `Stream` and the pool's `Lease`, checked against a model of
/// the documented contract; then calls that end while they wait. Cancelling a
/// waiting actor is `a_client_that_leaves_cancels_the_token_of_its_handler`. Every new
/// `Transport` should join the fixture. `PLENTY_TRANSPORT_SEEDS` sets the
/// number of seeds for longer runs.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
fn every_transport_keeps_the_same_contract() {
    let seeds: u64 = match std::env::var("PLENTY_TRANSPORT_SEEDS") {
        Ok(count) => count.parse().unwrap(),
        Err(_) => 60,
    };
    // A sequence of calls from a thread, a serial actor and a parallel actor.
    let sequences = "0 True 0 0 0\n1 True 0 0 0\n2 True 0 0 0\n";
    // Then from each of them: encrypted, call (-1 exchanges 3 MB, 1 reads, 2 writes, 3 starts TLS),
    // cancelled or out of time, the outcome, and whether the peer received a
    // correct prefix of the interrupted write.
    let mut waits = String::new();
    for (round, place) in [(3, "thread"), (4, "serial"), (5, "parallel")] {
        for (secure, calls) in [("False", &[-1, 1, 2, 3][..]), ("True", &[-1, 1, 2])] {
            for call in calls {
                let endings: &[_] = match call {
                    -1 => &[("False", "ok")],
                    // An actor is out of time only.
                    _ if place != "thread" => &[("False", "TimedOut")],
                    _ => &[("False", "TimedOut"), ("True", "Cancelled")],
                };
                for (cancelling, outcome) in endings {
                    for kind in ["stream", "lease"] {
                        waits += &format!(
                            "{place} {kind} {secure} {call} {cancelling} {outcome} True\n"
                        );
                    }
                }
            }
        }
        waits += &format!("{place} stream pieces ok\n{place} lease pieces ok\n");
        waits += &format!("{round} True 0 0 0\n");
    }
    let source = with_certificates(include_str!("fixtures/transport/conformance.plenty"));
    let dir = tempfile::tempdir().unwrap();
    let input = support::write_main(dir.path(), &source);
    for optimize in [false, true] {
        let executable = dir.path().join(format!("conformance-{optimize}"));
        let options = plenty::CompileOptions {
            optimize,
            ..Default::default()
        };
        plenty::compile_file_to_executable_with_options(&input, &executable, None, &options)
            .unwrap();
        // One process covers few enough seeds to stay within its time limit.
        for first in (1..=seeds).step_by(100) {
            let count = (seeds - first + 1).min(100);
            let waits = if first == 1 { waits.as_str() } else { "" };
            assert_eq!(
                run(&executable, &[first.to_string(), count.to_string()]),
                format!("{sequences}{waits}heaps 0\n"),
                "optimize={optimize} first={first}"
            );
        }
    }
}

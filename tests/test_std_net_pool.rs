//! `std.net.pool`: connections lent to threads and actors in turn. Each
//! fixture prints what a borrower or the pool's owner can observe; nothing
//! leaves 127.0.0.1.
mod support;

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod lending {
    use super::support;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

    /// How the fixture's connections are encrypted; see its prelude.
    const PLAIN: i64 = 0;
    const DIRECT: i64 = 1;
    const UPGRADED: i64 = 2;

    fn check(body: &str, modes: &[i64], expected: &str) {
        for &mode in modes {
            check_mode(body, mode, expected);
        }
    }

    fn check_mode(body: &str, mode: i64, expected: &str) {
        for optimize in [false, true] {
            let fixture = Fixture::compile(body, mode, optimize);
            assert_eq!(
                fixture.run(&[]),
                expected,
                "mode={mode} optimize={optimize}"
            );
        }
    }

    struct Fixture {
        executable: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Fixture {
        fn compile(body: &str, mode: i64, optimize: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let input = support::write_main(dir.path(), &concat_source(body, mode));
            let executable = dir.path().join("pool");
            let options = plenty::CompileOptions {
                optimize,
                ..Default::default()
            };
            plenty::compile_file_to_executable_with_options(&input, &executable, None, &options)
                .unwrap();
            Fixture {
                executable,
                _dir: dir,
            }
        }

        /// The output, without the modules of the errors in it.
        fn run(&self, arguments: &[String]) -> String {
            let output = support::output_within(
                Command::new(&self.executable).args(arguments),
                b"",
                Duration::from_secs(120),
            );
            String::from_utf8(support::assert_success(output).stdout)
                .unwrap()
                .replace("std.net.pool.LeaseError.", "")
                .replace("std.net.transport.TransportError.", "")
                .replace("std.net.NetError.", "")
                .replace("std.tls.TlsError.", "")
        }
    }

    fn concat_source(body: &str, mode: i64) -> String {
        let plain = "const mode: i64 = 0\n";
        let prelude = include_str!("fixtures/pool/prelude.plenty");
        assert!(prelude.contains(plain));
        format!("{prelude}{body}")
            .replace(plain, &format!("const mode: i64 = {mode}\n"))
            .replace("FIXTURES", &support::tls_fixtures())
    }

    #[test]
    fn actors_and_a_thread_share_one_connection() {
        check(
            include_str!("fixtures/pool/shared.plenty"),
            &[PLAIN, DIRECT, UPGRADED],
            "2 True\n\
             lent 0 idle 1 waiting 0 side 0 opened 1\n\
             True 150\n\
             connections 1 heaps 0\n",
        );
    }

    #[test]
    fn waiters_are_served_in_order_of_arrival() {
        check(
            include_str!("fixtures/pool/queue.plenty"),
            &[PLAIN, DIRECT, UPGRADED],
            "QueueFull\n\
             lent 1 idle 0 waiting 4 side 0 opened 2\n\
             True True 3\n\
             1\n2\n3\n4\n\
             lent 0 idle 1 waiting 0 side 0 opened 2\n",
        );
    }

    #[test]
    fn a_connection_in_an_unknown_state_is_never_lent_again() {
        check(
            include_str!("fixtures/pool/failures.plenty"),
            &[PLAIN, DIRECT, UPGRADED],
            "11\n\
             first mine old=False\n\
             again mine old=True\n\
             dropped mine old=False\n\
             timeout Transport(Net(TimedOut))\n\
             held 1 Transport(Closed) 0\n\
             Closed mine old=False\n\
             cancelled Transport(Net(Cancelled))\n\
             Closed mine old=False\n\
             3 Unread mine old=False\n\
             ok\n\
             late reply mine old=False\n\
             ok\n\
             closed by server mine old=False\n\
             StateTooLarge mine old=False\n\
             acquire TimedOut Cancelled\n\
             lent 1 idle 0 waiting 0 side 0 opened 8\n\
             side QueueFull\n\
             lent 1 idle 0 waiting 0 side 1 opened 9\n\
             ok ok\n\
             lent 0 idle 1 waiting 0 side 0 opened 9\n\
             accepted 8\n\
             expired False ok\n\
             expired False ok\n",
        );
    }

    #[test]
    fn a_server_that_closes_after_its_last_reply_fails_nothing() {
        check(
            include_str!("fixtures/pool/farewell.plenty"),
            &[PLAIN, DIRECT, UPGRADED],
            "stay: old=False rest=0 ok\n\
             close: old=True rest=0 ok\n\
             notice: old=False rest=7 Unread\n\
             notice, close: old=False rest=7 Unread\n\
             notice, close: old=False lent=0\n",
        );
    }

    #[test]
    fn a_cancelled_command_is_never_sent_and_ends_the_lease() {
        check(
            include_str!("fixtures/pool/cancelled.plenty"),
            &[PLAIN, DIRECT, UPGRADED],
            "write Transport(Net(Cancelled)) 0\n\
             lent 1 False False\n\
             Transport(Closed)\n\
             Transport(Closed)\n\
             Transport(Closed) Transport(Closed) Transport(Closed)\n\
             lent 0 False False\n\
             state Closed\n\
             Closed 0\n\
             lent 0 idle 0 waiting 0 side 0 opened 1\n\
             read Transport(Net(Cancelled)) 0\n\
             lent 1 False False\n\
             Transport(Closed)\n\
             Transport(Closed)\n\
             Transport(Closed) Transport(Closed) Transport(Closed)\n\
             lent 0 False False\n\
             state Closed\n\
             Closed 0\n\
             lent 0 idle 0 waiting 0 side 0 opened 2\n\
             received 0\n",
        );
    }

    #[test]
    fn a_large_write_waits_for_a_slow_reader() {
        check(
            include_str!("fixtures/pool/slow_reader.plenty"),
            &[PLAIN, DIRECT, UPGRADED],
            "done\nok True\n",
        );
    }

    #[test]
    fn closing_a_pool_ends_every_loan_and_wait() {
        check(
            include_str!("fixtures/pool/closing.plenty"),
            &[PLAIN, DIRECT, UPGRADED],
            "lent 2 idle 0 waiting 1 side 0 opened 1\n\
             reader 1 waiter Closed\n\
             close StillLent\n\
             open Closed\n\
             close ok\n\
             close ok\n\
             lent 0 idle 0 waiting 0 side 0 opened 0\n\
             stale Closed Closed\n\
             dropped Transport(Closed)\n\
             Closed\n\
             descriptors 0\n",
        );
    }

    #[test]
    fn an_actor_that_ends_in_any_state_frees_its_place() {
        check(
            include_str!("fixtures/pool/traps.plenty"),
            &[PLAIN],
            "trapped 500 100 parked 480\ndescriptors 0\nmemory True\n",
        );
    }

    #[test]
    fn an_actor_that_ends_in_any_state_of_an_encrypted_loan_frees_its_place() {
        check(
            include_str!("fixtures/pool/tls_traps.plenty"),
            &[DIRECT, UPGRADED],
            "trapped 200 stopped True\ndescriptors True\nmemory True\n",
        );
    }

    /// `PLENTY_POOL_STRESS_SEEDS` sets the number of seeds for longer runs.
    #[test]
    fn random_loans_never_mix_replies_or_leak() {
        let seeds: u64 = match std::env::var("PLENTY_POOL_STRESS_SEEDS") {
            Ok(count) => count.parse().unwrap(),
            Err(_) => 1,
        };
        for mode in [PLAIN, DIRECT, UPGRADED] {
            let stress = Fixture::compile(include_str!("fixtures/pool/stress.plenty"), mode, true);
            for seed in 1..=seeds {
                assert_eq!(
                    stress.run(&[seed.to_string()]),
                    "wrong 0 0\n\
                     unexpected 0 0 unfinished 0\n\
                     busy True\n\
                     lent 0 waiting 0 side 0 idle True\n\
                     close ok\n\
                     descriptors 0 heaps 0\n",
                    "mode={mode} seed={seed}"
                );
            }
        }
    }

    #[test]
    fn a_handshake_verifies_the_server_as_std_tls_does() {
        let refused = "lent 0 idle 0 waiting 0 side 0 opened 1\n";
        check(
            include_str!("fixtures/pool/security.plenty"),
            &[DIRECT, UPGRADED],
            &format!(
                "Transport(Tls(UntrustedCertificate)) True\n{refused}\
                 Transport(Tls(WrongHost)) True\n{refused}\
                 Transport(Tls(ExpiredCertificate)) True\n{refused}\
                 ok True\n{refused}\
                 name Transport(Tls(InvalidName))\n\
                 bare Transport(NoTlsConfig) False False\n\
                 offer True\n\
                 injected Transport(Unread) False True\n\
                 False True hello\n\
                 Transport(AlreadyEncrypted) False\n\
                 True True hello\n\
                 Transport(AlreadyEncrypted) False\n\
                 connections 1\n"
            ),
        );
    }
}

/// A lease refers to its borrower's heap, so an actor uses it within one
/// handler.
#[test]
fn a_lease_cannot_be_stored_in_a_node_or_sent() {
    let source = |field: &str, message: &str, body: &str| {
        format!(
            "from std.actor import Address, Context, Mail, stage
from std.net.pool import Lease, LeaseError

pub class Holder:
    value: {field}

    pub def started(self: &mut Holder, ctx: &mut Context[{message}, LeaseError]) -> Result[(), LeaseError]:
        Ok(())

    pub def receive(self: &mut Holder, mail: Mail[{message}, LeaseError], ctx: &mut Context[{message}, LeaseError]) -> Result[(), LeaseError]:
        Ok(())

    pub def spawn(self, tag: i64, child: Address, ctx: &mut Context[{message}, LeaseError]) -> Result[Option[Holder], LeaseError]:
        Ok(Nothing)

def use(lease: Lease) -> ():
    mut actors = stage[Holder, {message}, LeaseError](1, 1, 1).unwrap()
    {body}

def main() -> ():
    pass
"
        )
    };
    let error = support::check_file_error(&source(
        "Lease",
        "()",
        "drop(actors.start(Holder(lease), 65536))",
    ));
    assert!(
        error.contains("an actor node cannot hold `std.net.pool.Lease"),
        "{error}"
    );
    let error = support::check_file_error(&source(
        "i64",
        "Lease",
        "drop(actors.send(actors.start(Holder(1), 65536).unwrap(), lease))",
    ));
    assert!(error.contains("this resource cannot be copied"), "{error}");
}

#[test]
fn a_configuration_the_pool_cannot_hold_is_an_error() {
    let output = support::run_file_stdout(
        r#"import std.net.pool

def main() -> ():
    mut large = std.net.pool.config("127.0.0.1", 1u16).unwrap()
    large.max_connections = 65536
    match std.net.pool.create(large):
        case Ok(_):
            print("created").unwrap()
        case Err(error):
            print(error).unwrap()
"#,
    );
    assert_eq!(
        output,
        "std.net.pool.LeaseError.Allocation(AllocError.CapacityOverflow)"
    );
}

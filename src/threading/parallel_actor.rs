//! Type and operation boundaries of the private pinned actor stage.
use super::held::{Held, NODE_ADVICE};
use super::{ThreadOp, walk};
use crate::hash::HashSet;
use crate::op::{CompiledFn, Op, Ty};

#[derive(Clone, Debug, PartialEq)]
pub struct ParallelActor {
    pub node: Ty,
    pub message: Ty,
    pub error: Ty,
    pub callbacks: [String; 5],
}

impl ParallelActor {
    pub(crate) fn check_transfer(&self) -> Result<(), String> {
        // A node also serves as the parent's shared loan to the child spawn
        // hook. The text of the node that hook returns is copied into the
        // child's heap (`ThreadOp::OwnText`), as delivery copies mail.
        for (root, ty, node) in [
            ("node", &self.node, true),
            ("message", &self.message, false),
            ("error", &self.error, false),
        ] {
            let mut pending = vec![Held::root(ty.clone())];
            let mut seen = HashSet::default();
            while let Some(held) = pending.pop() {
                let ty = &held.ty;
                match ty {
                    _ if ty.is_numeric() => {}
                    Ty::Bool | Ty::Unit | Ty::Str | Ty::ByteStr => {}
                    Ty::Class(c)
                        if node
                            && c.name.as_ref() == crate::frontend::BYTES_CLASS
                            && matches!(c.get().fields.as_slice(), [(_, Ty::ByteStorage)]) => {}
                    // The pinned actor heap carries the cleanup entry for an
                    // accepted stream. Admit only the audited std.net layouts.
                    Ty::Class(c)
                        if node
                            && match (c.name.as_ref(), c.get().fields.as_slice()) {
                                ("std.net.TcpListener", [(field, Ty::File)]) => field == "_file",
                                ("std.net.TcpStream", [(field, Ty::Class(stream))]) => {
                                    field == "_stream"
                                        && stream.name.as_ref() == "std.io.FileStream"
                                        && matches!(stream.get().fields.as_slice(), [(name, Ty::File)] if name == "file")
                                }
                                _ => false,
                            } => {}
                    // Both Session variants own a Mutex<rustls::Connection>.
                    // Actor constructors rebuild the borrowed configuration's
                    // recipe in the current heap before storing the connection.
                    Ty::Class(c)
                        if node
                            && match (c.name.as_ref(), c.get().fields.as_slice()) {
                                ("std.tls.ServerConfig", [(handle, Ty::ByteStorage)]) => {
                                    handle == "_handle"
                                }
                                (
                                    "std.tls.Session",
                                    [(handle, Ty::ByteStorage), (closed, Ty::Bool)],
                                ) => handle == "_handle" && closed == "_closed",
                                _ => false,
                            } => {}
                    Ty::Callable(_) if node => {} // worker check certifies candidate bodies
                    Ty::Range(t)
                    | Ty::Box(t)
                    | Ty::Array(t, _)
                    | Ty::Slots(t, _)
                    | Ty::List(t)
                    | Ty::Clist(t)
                    | Ty::Set(t) => pending.push(held.item(t)),
                    Ty::Dict(k, v) => {
                        pending.extend([held.item(k), held.item(v)]);
                    }
                    Ty::Class(c) if node || c.get().destructor.is_none() => {
                        if seen.insert(ty.identity_name()) {
                            for (name, field) in &c.get().fields {
                                pending.push(held.field(name, field));
                            }
                        }
                    }
                    Ty::Enum(e) => {
                        if seen.insert(ty.identity_name()) {
                            pending.extend(held.payloads(e));
                        }
                    }
                    _ => {
                        let why = if node {
                            format!("it cannot be handed to another worker; {NODE_ADVICE}")
                        } else {
                            "it cannot be copied to another worker; use plain values, `str` or `list[u8]`".to_owned()
                        };
                        return Err(format!("a parallel actor {root} cannot hold {held}: {why}"));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Qualify the Context operations with private worker bindings and retain
/// the prohibition on entering another scheduler from a callback.
pub(super) fn check_operations(name: &str, function: &CompiledFn) -> Result<(), String> {
    let mut error = None;
    walk(&function.body, &mut |op| match op {
        Op::Thread(ThreadOp::StageAccess(state, operation))
            if !matches!((state, operation.as_str()),
                (Ty::Class(c), "stop" | "increment") if c.name.as_ref() == "std.actor.WorkerOperations")
                && !matches!((state, operation.as_str()),
                    (Ty::Class(c), "increment" | "send" | "stop_actor" | "kill" | "blocking_route" | "arm_http_retry" | "start_timer" | "cancel_timer" | "request_child" | "supervise" | "resize_mailbox" | "request" | "reply") if c.name.starts_with("std.actor.ParallelOperations["))
                && !matches!((state, operation.as_str()),
                    // Context selects these bindings only on serial turns.
                    (Ty::Class(c), "send" | "stop_actor" | "kill" | "blocking_route" | "spawn" | "watch" | "unwatch" | "after" | "every" | "cancel" | "spawn_isolated" | "restart" | "resize_mailbox" | "request" | "reply") if function.origins.standard_library && c.name.starts_with("std.actor.StageState[")) =>
        {
            error = Some(format!(
                "actor operation `{operation}` does not yet support parallel workers"
            ));
        }
        Op::Thread(ThreadOp::Admit)
            if function.origins.standard_library && name == "std.actor.admit_frame" => {}
        Op::Thread(
            ThreadOp::Run(_)
            | ThreadOp::Dispatch(..)
            | ThreadOp::Admit
            | ThreadOp::Handoff
            | ThreadOp::Forget(_)
            | ThreadOp::ParallelActor(_),
        ) => {
            error =
                Some("nested actor scheduling is unavailable in a parallel callback".to_owned());
        }
        _ => {}
    });
    error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {

    fn program(
        decls: &str,
        field: &str,
        mail: &str,
        started: &str,
        receive: &str,
        hook: &str,
    ) -> String {
        format!(
            r#"import native
import std.bytes
from std.actor import Address, Context, Mail, ParallelStage, parallel_stage, stage
{decls}
pub class Node:
    state: {field}
    pub def started(self: &mut Node, ctx: &mut Context[{mail}, AllocError]) -> Result[(), AllocError]:
        {started}
        Ok(())
    pub def receive(self: &mut Node, message: Mail[{mail}, AllocError], ctx: &mut Context[{mail}, AllocError]) -> Result[(), AllocError]:
        {receive}
        Ok(())
    pub def spawn(self, tag: i64, child: Address, ctx: &mut Context[{mail}, AllocError]) -> Result[Option[Node], AllocError]:
        {hook}
        Ok(Nothing)
def main() -> ():
    drop(parallel_stage[Node, {mail}, AllocError](2, 1, 1, 2))
"#
        )
    }

    #[test]
    fn public_parallel_http_checks_the_factory_and_handler() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main.plenty");
        std::fs::write(
            dir.path().join("native.plentyi"),
            "pub extern def read() -> i32 = \"getpid\"\n",
        )
        .unwrap();
        let check = |source: &str| {
            std::fs::write(&main, source).unwrap();
            crate::check_file(&main, None).map_err(|why| why.to_string())
        };
        let template = r#"import native
import std.net
import std.actor.http.server as server
from std.sync import CancellationToken
pub class Handler:
    pub value: i64
    pub def handle(self: &mut Handler, request: server.Request, response: &mut server.Response) -> Result[(), server.ServerError]:
        response.send_text(200, "ok")
def create() -> Result[Handler, server.ServerError]:
    Ok(Handler(1))
def main() -> ():
    listener = std.net.listen(&std.net.loopback_v4(0u16), 1).unwrap()
    drop(server.serve_parallel(listener, create, &server.config(), &CancellationToken().unwrap(), 1))
"#;
        check(template).unwrap();
        let text = template
            .replace("value: i64", "value: str")
            .replace("Handler(1)", "Handler(\"state\")");
        check(&text).unwrap();
        for (src, expected) in [
            (
                template.replace(
                    "    Ok(Handler(1))",
                    "    drop(native.read())\n    Ok(Handler(1))",
                ),
                "getpid",
            ),
            (
                template.replace(
                    "        response.send_text",
                    "        drop(native.read())\n        response.send_text",
                ),
                "getpid",
            ),
        ] {
            let why = check(&src).unwrap_err();
            assert!(why.contains(expected), "{why}");
            if expected == "getpid" {
                check(
                    &src.replace("serve_parallel", "serve")
                        .replace("unwrap(), 1))", "unwrap()))"),
                )
                .unwrap();
            }
        }
        for helper in ["HttpWorkers", "http_workers", "http_retry"] {
            let src = format!("from std.actor import {helper}\ndef main() -> ():\n    pass\n");
            let why = check(&src).unwrap_err();
            assert!(why.contains("private") && why.contains(helper), "{why}");
            let qualified = format!(
                "import std.actor\nimport std.actor.http.server\ndef main() -> ():\n    drop(std.actor.{helper}[i64, i64, i64](1, 1, 1))\n"
            );
            let why = check(&qualified).unwrap_err();
            assert!(why.contains("private") && why.contains(helper), "{why}");
        }
    }

    #[test]
    fn parallel_actor_certifies_only_the_selected_instantiation() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main.plenty");
        std::fs::write(
            dir.path().join("native.plentyi"),
            r#"pub extern def read() -> i32 = "getpid"
"#,
        )
        .unwrap();
        let check = |source: &str| {
            std::fs::write(&main, source).unwrap();
            crate::check_file(&main, None).map_err(|e| e.to_string())
        };
        let valid = program(
            "pub class Payload:\n    words: list[str]\n    body: list[u8]",
            "i64",
            "Payload",
            "ctx.stop()",
            "pass",
            "pass",
        );
        check(&valid).unwrap();
        let (definitions, _) = valid.split_once("def main()").unwrap();
        let movable = format!(
            "{definitions}{}",
            r#"class ControllerOwner:
    stage: ParallelStage[Node, Payload, AllocError]
def drop_stage(owner: ControllerOwner) -> ():
    drop(owner)
def main() -> ():
    actors = parallel_stage[Node, Payload, AllocError](2, 1, 1, 2).unwrap()
    with spawn(drop_stage, ControllerOwner(actors)).unwrap() as task:
        drop(task.join())
"#
        );
        let worker_constructor = valid.replace("def main()", "def build()")
            + "def main() -> ():\n    with spawn(build).unwrap() as task:\n        drop(task.join())\n";
        for application in [movable, worker_constructor] {
            let reason = check(&application).unwrap_err();
            assert!(
                reason.contains("executor and future handles cannot enter worker threads"),
                "{reason}"
            );
        }
        check(&program(
            "",
            "std.bytes.Bytes",
            "i64",
            "pass",
            "pass",
            "pass",
        ))
        .unwrap();
        let socket_mail = program(
            "from std.net import TcpStream",
            "i64",
            "TcpStream",
            "pass",
            "pass",
            "pass",
        );
        let diagnostic = check(&socket_mail).unwrap_err();
        assert!(
            diagnostic.contains("message cannot hold `std.net.TcpStream`:"),
            "{diagnostic}"
        );
        for name in ["Session", "ServerConfig"] {
            let import = format!("from std.tls import {name}");
            let mail = program(&import, "i64", name, "pass", "pass", "pass");
            assert!(
                check(&mail)
                    .unwrap_err()
                    .contains(&format!("message cannot hold `std.tls.{name}`:"))
            );
            let error =
                program(&import, "i64", "i64", "pass", "pass", "pass").replace("AllocError", name);
            assert!(
                check(&error)
                    .unwrap_err()
                    .contains(&format!("error cannot hold `std.tls.{name}`:"))
            );
        }
        for name in ["ClientConfig", "TrustRoots"] {
            let source = program(
                &format!("from std.tls import {name}"),
                name,
                "i64",
                "pass",
                "pass",
                "pass",
            );
            let why = check(&source).unwrap_err();
            assert!(
                why.contains(&format!("`std.tls.{name}` (field `state` of `Node`)")),
                "{why}"
            );
        }
        let buffer_mail = valid.replace("body: list[u8]", "body: std.bytes.Bytes");
        let diagnostic = check(&buffer_mail).unwrap_err();
        assert!(
            diagnostic
                .contains("message cannot hold `std.bytes.Bytes` (field `body` of `Payload`)")
                && diagnostic.contains("use plain values, `str` or `list[u8]`"),
            "{diagnostic}"
        );
        let serial = program("", "i64", "i64", "drop(native.read())", "pass", "pass");
        let serial_node = serial
            [serial.find("pub class Node:").unwrap()..serial.find("def main()").unwrap()]
            .replace("Node", "SerialNode");
        let mixed = valid.replace("def main() -> ():", &format!("{serial_node}def main() -> ():\n    drop(stage[SerialNode, i64, AllocError](1, 1, 1))"));
        check(&mixed).unwrap();

        let error_alias = program(
            "pub class ActorFailure:\n    alias: Shared[i64]",
            "i64",
            "i64",
            "pass",
            "pass",
            "pass",
        )
        .replace("AllocError", "ActorFailure");
        let diagnostic = check(&error_alias).unwrap_err();
        assert!(
            diagnostic
                .contains("error cannot hold `Shared[i64]` (field `alias` of `ActorFailure`)"),
            "{diagnostic}"
        );
        for (src, needed) in [
            (
                program("", "File", "i64", "pass", "pass", "pass"),
                vec!["node cannot hold `File` (field `state` of `Node`)", "`str`"],
            ),
            (
                program(
                    "from std.io import FileStream",
                    "FileStream",
                    "i64",
                    "pass",
                    "pass",
                    "pass",
                ),
                vec!["node cannot hold `std.io.FileStream` (field `state` of `Node`)"],
            ),
            (
                program(
                    "pub class Payload:\n    alias: Shared[i64]",
                    "i64",
                    "Payload",
                    "pass",
                    "pass",
                    "pass",
                ),
                vec!["message cannot hold `Shared[i64]` (field `alias` of `Payload`)"],
            ),
            (
                program(
                    "def helper() -> ():\n    drop(native.read())",
                    "i64",
                    "i64",
                    "pass",
                    "helper()",
                    "pass",
                ),
                vec!["Node.receive", "helper", "getpid"],
            ),
            (
                program("", "i64", "i64", "pass", "pass", "drop(native.read())"),
                vec!["Node.spawn", "getpid"],
            ),
            (
                program(
                    "class Guard:\n    value: i64\n    def __del__(self) -> ():\n        drop(native.read())",
                    "i64",
                    "i64",
                    "drop(Guard(1))",
                    "pass",
                    "pass",
                ),
                vec!["Node.started", "getpid"],
            ),
            (
                program(
                    "def invoke(f: Callable[[], i32]) -> ():\n    drop(f())\ndef indirect() -> i32:\n    native.read()",
                    "i64",
                    "i64",
                    "invoke(indirect)",
                    "pass",
                    "pass",
                ),
                vec!["indirect", "getpid"],
            ),
        ] {
            let error = check(&src).unwrap_err();
            for text in needed {
                assert!(error.contains(text), "{text}: {error}");
            }
            let serial = src
                .replace("drop(parallel_stage[Node,", "drop(stage[Node,")
                .replace("](2, 1, 1, 2))", "](1, 1, 1))");
            check(&serial).unwrap();
        }
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn parallel_actor_counters_across_pinned_callbacks() {
        run_worker_fixture(
            "stage_control",
            &[
                "-Wl,--wrap=epoll_wait,--wrap=poll,--wrap=pthread_create,--wrap=plenty_actor_heap,--wrap=plenty_actor_admit_with_selector,--wrap=eventfd",
            ],
            concat!(
                "1 1\n8192 18446744073709551615 0 0\n1 1\n16384 18446744073709551615 0 0\n",
                "0 0 0\n0 0 0\nTrue 0 0 0\nTrue 2048 0\nTrue 1 -5 0\nTrue 0\n",
                "True 0\nTrue True True True 1 1\nTrue True True\nTrue 2 0\nTrue True True 1024 0\nTrue True True 0\n",
                "True True\n2 0 True\nTrue True\n0 0 True\nTrue True\n0 0 True\n",
                "True True\n0 0 True\nTrue True\n0 0 True\nTrue True\n0 0 True\n",
                "True True\n0 True\nTrue True\n0 True\nTrue True\n0 True\nTrue True\n0 True\nTrue True\n0 True\n",
                "True 6 4 1 0\nTrue 20 1 1 0\nTrue 20 1 1 0\nTrue 20 1 1 0\n",
                "True 20 0 1 0\nTrue 20 0 1 0\nTrue 20 2 1 0\nTrue 20 16 1 0\nTrue 4 0 0 0\nTrue 4 2 2 0\n",
                "True 2 3 1 0\nTrue 2 2 1 0\nTrue 2 2 1 0\nTrue 2 2 1 0\nTrue 2 2 0 0\n",
                "True 2 1 1 0\nTrue 2 1 1 0\nTrue 2 4 1 0\nTrue 2 1 1 0\n",
                "True 2 2 1 0\nTrue 2 1 0 0\nTrue 2 1 0 0\n",
                "True False 2 0 0\nTrue False 1 0 0\nTrue True 1 0 0\nTrue False 1 0 0\nTrue 0\nTrue 0\nTrue 0\nTrue 3 0\nTrue -1 0\nTrue 0\nTrue 7 0\nTrue 7 0\nTrue True True 1\nTrue 4 0\nTrue 0\nTrue True 3 4 False\nTrue True True 6 0 True\nTrue True True True 5 5 30 0\nTrue True True True 0\n"
            ),
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_worker_lifetime_guard_and_host_signal() {
        use std::{os::unix::process::ExitStatusExt, path::Path, process::Command};

        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/actor/worker_lifetime");
        run_worker_fixture_dir(
            &fixture,
            &["-Wl,--wrap=pthread_create,--wrap=pthread_join,--wrap=eventfd,--wrap=epoll_create1"],
            |exe| {
                expect_worker_output(
                    "True\nTrue\nstart 11 True\nstart 11 True\nstart 24 True\nwait 23 True\nTrue True\nTrue 0\n",
                )(exe);
                let output = Command::new("sh")
                    .args(["-c", r#"ulimit -c 0; exec "$1""#, "actor-guard"])
                    .arg(exe)
                    .env("PLENTY_TEST_PINNED_STACK_OVERFLOW", "1")
                    .output()
                    .unwrap();
                assert_eq!(output.status.signal(), Some(6), "{output:?}");
                assert_eq!(output.stderr, b"error: stack overflow\n", "{output:?}");
            },
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_start_runs_only_the_new_roots_first_turn() {
        run_worker_fixture(
            "root_start",
            &[],
            "True True\nTrue 1 3\nTrue 2 3\nTrue 3 3\nTrue\nTrue 0 0 1\nTrue 1024 2 1 3 0\n4 0\n",
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_accepted_tcp_handoff() {
        run_worker_fixture(
            "tcp_handoff",
            &["-Wl,--wrap=accept4,--wrap=close"],
            "True 0\nTrue 0\nTrue 0\nTrue 0\nTrue 0\n",
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_tls_child_handoff_and_rotation() {
        use std::{fs, path::Path};

        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let fixture = tempfile::tempdir().unwrap();
        for file in ["main.plenty", "hooks.plentyi", "threads.c"] {
            fs::copy(
                fixtures.join("actor/tls_child_handoff").join(file),
                fixture.path().join(file),
            )
            .unwrap();
        }
        for pem in ["ca.pem", "leaf.pem", "leaf.key", "second.pem"] {
            fs::copy(fixtures.join("tls").join(pem), fixture.path().join(pem)).unwrap();
        }
        run_worker_fixture_dir(
            fixture.path(),
            &["-Wl,--wrap=accept4,--wrap=close,--wrap=plenty_actor_heap"],
            expect_worker_output("True True\nTrue\nTrue\n"),
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_accepted_tcp_write_pressure() {
        run_worker_fixture(
            "tcp_write_pressure",
            &["-Wl,--wrap=accept4,--wrap=send,--wrap=close"],
            "True True 2\n0\nTrue True 2\n0\n",
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_http_admission_and_drain() {
        run_worker_fixture(
            "http_parallel",
            &[
                "-Wl,--wrap=accept4,--wrap=close,--wrap=send,--wrap=setsockopt,--wrap=plenty_actor_heap,--wrap=plenty_actor_handoff,--wrap=poll",
            ],
            "2 0 0 True\n0 0\n1 0 0 False\n0 0\n0 0 0 False\n0 0\n2 0 0 True\n0 0\ninvalid workers 0 0\ninvalid workers 0 0\nadmission stopped 0 0\n",
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_http_direct_completion_with_parked_acceptor() {
        check_http_source_fixture("http_direct", &[], "2 0 False 0 0\n");
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_http_retry_after_copy_rollback() {
        check_http_source_fixture(
            "http_rollback",
            &["-Wl,--wrap=plenty_actor_heap"],
            "1 0 0\n",
        );
    }

    #[test]
    fn blocking_worker_checks_reachable_code_and_error_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let fixture = repo.join("tests/fixtures/actor/blocking_worker");
        std::fs::write(
            dir.path().join("hooks.plentyi"),
            format!(
                "{}\npub extern def unqualified() -> i32 = \"getpid\"\n",
                std::fs::read_to_string(fixture.join("hooks.plentyi")).unwrap()
            ),
        )
        .unwrap();
        let source = std::fs::read_to_string(fixture.join("main.plenty")).unwrap();
        let path = dir.path().join("main.plenty");
        let check = |source: &str| {
            std::fs::write(&path, source).unwrap();
            crate::check_file(&path, None).map_err(|why| why.to_string())
        };
        check(&source).unwrap();
        for (program, expected) in [
            (
                source.replace("    First", "    First(i64)"),
                "fieldless enum",
            ),
            (
                source
                    .replace(
                        "def respond",
                        "def forbidden() -> ():\n    drop(hooks.unqualified())\n\ndef respond",
                    )
                    .replace("    if input", "    forbidden()\n    if input"),
                "getpid",
            ),
            (
                source
                    .replace(
                        "def respond",
                        "from std.actor import heaps_live\n\ndef respond",
                    )
                    .replace("    if input", "    drop(heaps_live())\n    if input"),
                "actor and thread operations",
            ),
            (
                source.replace(
                    "    qualification_blocking[Outcome](respond, hooks.launch)",
                    "    drop(__actor_blocking_code(respond))",
                ),
                "reserved",
            ),
        ] {
            let why = check(&program).unwrap_err();
            assert!(why.contains(expected), "{why}");
        }
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    fn check_http_source_fixture(name: &str, flags: &[&str], expected: &str) {
        use std::{fs, path::Path};

        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let fixture = repo.join("tests/fixtures/actor").join(name);
        let dir = tempfile::tempdir().unwrap();
        // Keep the observer in the HTTP module so it can inspect each
        // owner's private state immediately around the production callbacks.
        let mut source =
            fs::read_to_string(repo.join("stdlib/std/actor/http/server.plenty")).unwrap();
        // This fixture runs a copy of the HTTP source outside the built-in
        // module, where reserved primitives are rejected. Use the test-only
        // bridge to the retry wake. No fixture asks whether its client left,
        // so the copy has no peer watch.
        for (private_call, replacement) in [
            (
                "std.actor.http_retry(context, resume)",
                "std.actor.qualification_http_retry(context, resume)",
            ),
            ("        drop(__ready_peer(socket.descriptor()))\n", ""),
            ("            drop(__ready_peer_forget())\n", ""),
            ("match __ready_peer_token():", "match CancellationToken():"),
            (
                "ServerError.Net(from_io_error(error))",
                "ServerError.Allocation(error)",
            ),
        ] {
            assert_eq!(source.matches(private_call).count(), 1, "{private_call}");
            source = source.replacen(private_call, replacement, 1);
        }
        source.push_str(&fs::read_to_string(fixture.join("probe.plenty")).unwrap());
        fs::write(dir.path().join("main.plenty"), source).unwrap();
        for file in ["threads.c", "hooks.plentyi"] {
            fs::copy(fixture.join(file), dir.path().join(file)).unwrap();
        }
        run_worker_fixture_dir(dir.path(), flags, expect_worker_output(expected));
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn blocking_worker_native_trampoline() {
        run_worker_fixture("blocking_worker", &[], "True True\n");
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_parked_dns_completion_and_shutdown() {
        run_worker_fixture(
            "pinned_dns",
            &["-Wl,--wrap=getaddrinfo,--wrap=socketpair", "-lresolv"],
            "True 0\n1 0\nTrue 0\n0 0\n",
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_controller_observes_and_reuses_workers() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/actor/parallel_controller");
        check_worker_program(
            &fixture,
            crate::CompileOptions {
                test_hooks: true,
                ..Default::default()
            },
            expect_worker_output(""),
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    #[test]
    fn parallel_actor_workers_observe_counters_registered_between_runs() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/actor/counter_publication");
        check_worker_program(
            &fixture,
            crate::CompileOptions {
                test_hooks: true,
                ..Default::default()
            },
            expect_worker_output("42 4 True 7 0\n"),
        );
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    fn run_worker_fixture(name: &str, link_flags: &[&str], expected: &str) {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/actor")
            .join(name);
        run_worker_fixture_dir(&fixture, link_flags, expect_worker_output(expected));
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    fn run_worker_fixture_dir(
        fixture: &std::path::Path,
        link_flags: &[&str],
        check: impl Fn(&std::path::Path),
    ) {
        use std::process::Command;

        let dir = tempfile::tempdir().unwrap();
        let object = dir.path().join("threads.o");
        assert!(
            Command::new("cc")
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-c"])
                .arg(fixture.join("threads.c"))
                .arg("-o")
                .arg(&object)
                .status()
                .unwrap()
                .success()
        );
        let options = crate::CompileOptions {
            link_args: std::iter::once(object.as_os_str().into())
                .chain(link_flags.iter().map(Into::into))
                .collect(),
            ..Default::default()
        };
        check_worker_program(fixture, options, check);
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    fn check_worker_program(
        fixture: &std::path::Path,
        mut options: crate::CompileOptions,
        check: impl Fn(&std::path::Path),
    ) {
        let dir = tempfile::tempdir().unwrap();
        for optimize in [false, true] {
            options.optimize = optimize;
            let exe = dir.path().join("actors");
            crate::compile_file_to_executable_with_options(
                &fixture.join("main.plenty"),
                &exe,
                None,
                &options,
            )
            .unwrap();
            check(&exe);
        }
    }

    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    fn expect_worker_output(expected: &str) -> impl Fn(&std::path::Path) + '_ {
        move |exe| {
            let output = std::process::Command::new(exe).output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
        }
    }
}

#[cfg(all(
    test,
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
#[test]
#[ignore = "manual HTTP measurement using two physical cores, loopback and ApacheBench"]
fn measure_parallel_actor_http_workers() {
    use std::{path::Path, process::Command};

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/actor_http");
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("http-server");
    crate::compile_file_to_executable(&fixture.join("parallel_bench.plenty"), &exe, None).unwrap();
    assert!(
        Command::new("python3")
            .arg("-B")
            .arg(fixture.join("parallel_bench.py"))
            .arg(exe)
            .status()
            .unwrap()
            .success()
    );
}

//! The actor contract uses the normal compiler and package entry points.
mod support;
use std::path::Path;
use std::process::Command;

fn actor(action: &str) -> String {
    format!(
        r#"from std.actor import Address, Context, Mail, stage

pub class Actor:
    value: i64

    pub def started(self: &mut Actor, ctx: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        {action}
        Ok(())

    pub def receive(self: &mut Actor, mail: Mail[i64, AllocError], ctx: &mut Context[i64, AllocError]) -> Result[(), AllocError]:
        Ok(())

    pub def spawn(self, tag: i64, child: Address, ctx: &mut Context[i64, AllocError]) -> Result[Option[Actor], AllocError]:
        Ok(Nothing)

def main() -> ():
    mut actors = stage[Actor, i64, AllocError](2, 2, 1).unwrap()
    drop(actors.start(Actor(1), 65536).unwrap())
"#
    )
}

fn check(path: &Path) -> Result<(), String> {
    plenty::check_file(path, None).map_err(|error| error.to_string())
}

#[test]
fn actor_checks_dependency_edits_in_check_and_build() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let dep = dir.path().join("cache");
    for (root, name, dependencies) in [
        (&app, "app", "cache = { path = \"../cache\" }"),
        (&dep, "cache", ""),
    ] {
        support::write_file(
            &root.join("plenty.toml"),
            &format!(
                "manifest-version = 1\n[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n[dependencies]\n{dependencies}\n"
            ),
        );
    }
    let main = app.join("src/main.plenty");
    let helper = dep.join("src/lib.plenty");
    let source = format!("import cache\n{}", actor("cache.fetch(self.value)"));
    support::write_file(&main, &source);
    let helper_source = r#"from std.time import sleep, seconds

def read_reply(key: i64) -> ():
    pass

def retry(depth: i64, read: Callable[[i64], ()]) -> ():
    if depth > 0:
        retry(depth.wrapping_sub(1), read)
    else:
        read(depth)

pub def fetch[T](key: T) -> ():
    retry(1, read_reply)
"#;
    support::write_file(&helper, helper_source);
    let run = |cmd| {
        Command::new(env!("CARGO_BIN_EXE_plenty"))
            .args([cmd, "--offline"])
            .current_dir(&app)
            .output()
            .unwrap()
    };
    let initial = run("check");
    assert!(
        initial.status.success(),
        "{}",
        String::from_utf8_lossy(&initial.stderr)
    );
    support::write_file(
        &helper,
        &helper_source.replace("    pass", "    sleep(&seconds(0))"),
    );
    for command in ["check", "build"] {
        let output = run(command);
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        for context in [
            "actor callback",
            "Actor.started",
            "fetch",
            "retry",
            "read_reply",
            "lib.plenty",
        ] {
            assert!(message.contains(context), "{message}");
        }
    }
    support::write_file(
        &main,
        "import cache\ndef main() -> ():\n    cache.fetch(42)\n",
    );
    let ordinary = run("check");
    assert!(
        ordinary.status.success(),
        "{}",
        String::from_utf8_lossy(&ordinary.stderr)
    );
}

#[test]
fn trusted_named_and_indirect_foreign_calls_use_only_the_declared_blocking_effect() {
    let dir = tempfile::tempdir().unwrap();
    let main = support::write_main(
        dir.path(),
        &format!("import native\n{}", actor("native.call()")),
    );
    let interface = dir.path().join("native.plentyi");
    for (declaration, call, symbol) in [
        (
            "@thread_safe\npub extern def ready() -> i32 = \"getpid\"\n",
            "drop(ready())",
            "getpid",
        ),
        (
            "pub opaque Entry\npub extern def invoke(p: Entry) -> i32 = p\n",
            "drop(invoke(Entry.null()))",
            "indirect",
        ),
    ] {
        let safe = format!("{declaration}pub def call() -> ():\n    {call}\n");
        support::write_file(&interface, &safe);
        check(&main).unwrap();
        support::write_file(
            &interface,
            &safe.replace("pub extern", "@may_block\npub extern"),
        );
        let error = check(&main).unwrap_err();
        for context in ["Actor.started", "@may_block", symbol] {
            assert!(error.contains(context), "{error}");
        }
    }
    support::write_file(
        &interface,
        "@may_block\nextern def a() -> i32 = \"getpid\"\nextern def b() -> i32 = \"getpid\"\npub def call() -> ():\n    drop(a())\n    drop(b())\n",
    );
    assert!(
        check(&main)
            .unwrap_err()
            .contains("conflicting `@may_block`")
    );
    support::write_file(&interface, "@may_block\npub def call() -> ():\n    pass\n");
    assert!(
        check(&main)
            .unwrap_err()
            .contains("applies only to `extern def`")
    );
}

#[test]
fn actor_follows_generator_resumption_and_error_path_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let generator = "def items() -> Generator[i64]:\n    print(42).unwrap()\n    yield 1\n";
    let main = support::write_main(
        dir.path(),
        &format!("{generator}{}", actor("drop(items())")),
    );
    check(&main).unwrap();
    support::write_file(
        &main,
        &format!(
            "{generator}{}",
            actor("for item in items():\n            self.value = item")
        ),
    );
    let error = check(&main).unwrap_err();
    assert!(
        error.contains("items") && error.contains("print"),
        "{error}"
    );

    let guard = "class Guard:\n    tag: i64\n    def __del__(self) -> ():\n        print(self.tag).unwrap()\ndef read() -> Result[(), AllocError]:\n    guard = Guard(1)\n    values: list[i64] = [guard.tag]?\n    Ok(())\n";
    support::write_file(&main, &format!("{guard}{}", actor("read()?")));
    let error = check(&main).unwrap_err();
    assert!(
        error.contains("Guard.__del__") && error.contains("print"),
        "{error}"
    );
}

#[test]
fn fresh_generator_cleanup_releases_only_captured_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let definitions = "class Guard:\n    tag: i64\n    def __del__(self) -> ():\n        print(self.tag).unwrap()\ndef records() -> Generator[i64]:\n    item = Guard(1)\n    yield item.tag\ndef captures(item: Guard) -> Generator[i64]:\n    yield item.tag\n";
    for (body, allowed) in [
        ("drop(records())", true),
        ("items = records()\n        drop(items)", true),
        ("mut items = records()\n        drop(next(items))", false),
        ("drop(captures(Guard(42)))", false),
    ] {
        let main = support::write_main(dir.path(), &format!("{definitions}{}", actor(body)));
        let result = check(&main);
        if allowed {
            result.unwrap();
        } else {
            let error = result.unwrap_err();
            assert!(
                error.contains("Guard.__del__") && error.contains("print"),
                "{error}"
            );
        }
    }
}

#[test]
fn generated_interfaces_keep_inferred_effects_and_change_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib.plenty");
    let interface = dir.path().join("cache.plentyi");
    let main = support::write_main(
        dir.path(),
        &format!("import cache\n{}", actor("drop(cache.fetch())")),
    );
    let mut previous = None;
    for (helper, may_block) in [("pass", false), ("sleep(&seconds(0))", true)] {
        support::write_file(
            &lib,
            &format!(
                "from std.time import seconds, sleep\ndef helper() -> ():\n    {helper}\nexport def fetch() -> i32 = \"cache_fetch\":\n    helper()\n    7\n"
            ),
        );
        let binary = dir.path().join("cache.a");
        let artifacts = plenty::compile_file_to_library(
            &lib,
            &binary,
            None,
            &plenty::LibraryOptions::new("cache", plenty::LibraryKind::Static),
        )
        .unwrap();
        let static_source = std::fs::read_to_string(&artifacts.interface).unwrap();
        let dynamic_source = plenty::runtime_interface_source(&lib, None, "cache").unwrap();
        for (generated, raw) in [
            (&static_source, "_plenty_c_fetch"),
            (&dynamic_source, "_call0"),
        ] {
            assert_eq!(
                generated.contains(&format!("@may_block\nextern def {raw}(")),
                may_block,
                "{generated}"
            );
        }
        support::write_file(&interface, &static_source);
        assert_eq!(check(&main).is_err(), may_block);
        let fingerprint = plenty::read_library_interfaces(&binary)
            .unwrap()
            .remove(0)
            .fingerprint
            .unwrap();
        if let Some(old) = previous {
            assert_ne!(old, fingerprint);
        }
        previous = Some(fingerprint);
    }
}

#[test]
fn editor_reports_the_actor_call_site_from_unsaved_text() {
    let dir = tempfile::tempdir().unwrap();
    let main = support::write_main(dir.path(), &actor("pass"));
    let edited = actor("print(self.value).unwrap()");
    let line = edited
        .lines()
        .position(|line| line.contains("print(self.value)"))
        .unwrap() as u32
        + 1;
    let overlay = [(main.clone(), edited)].into_iter().collect();
    let analysis = plenty::ide::analyze(&main, None, overlay);
    let diagnostic = analysis
        .diagnostics
        .iter()
        .find(|d| d.message.contains("actor callback"))
        .expect("actor diagnostic in editor");
    assert_eq!(diagnostic.line, line);
    assert!(diagnostic.message.contains("Actor.started") && diagnostic.message.contains("print"));
}

#[test]
fn an_actor_can_format_text_in_memory_but_stderr_formatting_is_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let main = support::write_main(
        dir.path(),
        &actor("drop(f\"answer {self.value}\".unwrap())"),
    );
    check(&main).unwrap();
    let source = format!(
        "import std.fmt\n{}",
        actor(
            "mut out = std.fmt.stderr_formatter(100, 8).unwrap()\n        out.text(\"answer\").unwrap()"
        )
    );
    support::write_file(&main, &source);
    let error = check(&main).unwrap_err();
    assert!(
        error.contains("Actor.started") && error.contains("Stderr"),
        "{error}"
    );
}

#[test]
fn actor_socket_transfers_and_single_descriptor_waits_are_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let imports = r#"import std.bytes
from std.net import bind_udp, connect, listen, loopback_v4
from std.time import deadline_after, monotonic_now, seconds
from std.sync import CancellationToken
"#;
    let calls = r#"address = loopback_v4(0u16)
        token = CancellationToken().unwrap()
        deadline = deadline_after(&monotonic_now(), &seconds(0)).unwrap()
        mut buffer = std.bytes.empty().unwrap()
        listener = listen(&address, 1).unwrap()
        drop(listener.accept(&deadline, &token))
        mut stream = connect(&address, &deadline, &token).unwrap()
        drop(stream.read_now(&mut buffer, 0, 0))
        drop(stream.write_now(b"x"))
        drop(stream.read(&mut buffer, 0, 0))
        drop(stream.write(b"x"))
        drop(stream.read_before(&mut buffer, 0, 0, &deadline, &token))
        drop(stream.write_all_before(b"x", &deadline, &token))
        mut udp = bind_udp(&address).unwrap()
        drop(udp.send_to(b"x", &address, &deadline, &token))
        drop(udp.receive_from(&mut buffer, 0, 0, &deadline, &token))"#;
    let source = format!("{imports}{}", actor(calls));
    let main = support::write_main(dir.path(), &source);
    check(&main).unwrap();
}

#[test]
fn raw_file_transfers_and_selector_waits_still_block_actors() {
    let dir = tempfile::tempdir().unwrap();
    let setup = "import std.bytes\nfrom std.io import FileStream\nfrom std.ready import Selector\nfrom std.time import deadline_after, monotonic_now, seconds\nfrom std.sync import CancellationToken\n";
    for (resource, call, leaf) in [
        ("FileStream", "read(&mut bytes, 0, 0)", "__io_file_read"),
        ("FileStream", "write(b\"x\")", "__io_file_write"),
        (
            "Selector",
            "wait(&deadline_after(&monotonic_now(), &seconds(0)).unwrap(), &CancellationToken().unwrap())",
            "__ready_select",
        ),
    ] {
        let callback = format!(
            "match &mut self.resource:\n            case Some(value):\n                mut bytes = std.bytes.empty().unwrap()\n                drop(value.{call})\n            case Nothing:\n                pass"
        );
        let source = actor(&callback)
            .replace(
                "    value: i64",
                &format!("    resource: Option[{resource}]"),
            )
            .replace("Actor(1)", "Actor(Nothing)");
        let main = support::write_main(dir.path(), &format!("{setup}{source}"));
        let error = check(&main).unwrap_err();
        assert!(
            error.contains("Actor.started") && error.contains(leaf),
            "{error}"
        );
    }
}

#[test]
fn stage_checks_spawn_and_orderly_node_destruction() {
    let dir = tempfile::tempdir().unwrap();
    let base = actor("drop(ctx.spawn(1, 65536).unwrap())");
    for (source, callback) in [
        (base.replace("        Ok(Nothing)", "        print(tag).unwrap()\n        Ok(Nothing)"), "Actor.spawn"),
        (base.replace("    value: i64", "    value: i64\n\n    def __del__(self) -> ():\n        print(self.value).unwrap()"), "Actor.__del__"),
    ] {
        let main = support::write_main(dir.path(), &source);
        let error = check(&main).unwrap_err();
        assert!(error.contains(callback) && error.contains("print"), "{error}");
    }
}

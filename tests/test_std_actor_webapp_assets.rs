//! The browser files of `std.actor.webapp.assets`, which the compiler embeds.
mod support;

use std::process::Command;

const PHOENIX_JS: &[u8] = include_bytes!("../stdlib/std/actor/webapp/assets/phoenix.min.js");
const PHOENIX_LICENSE: &[u8] =
    include_bytes!("../stdlib/std/actor/webapp/assets/phoenix-LICENSE.md");
const LIVE_JS: &[u8] = include_bytes!("../stdlib/std/actor/webapp/assets/live.js");

fn build(source: &str) -> (Vec<u8>, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.plenty");
    std::fs::write(&main, source).unwrap();
    let executable = dir.path().join("program");
    plenty::compile_file_to_executable(&main, &executable, None).unwrap();
    let output = Command::new(&executable).output().unwrap();
    assert!(output.status.success());
    (std::fs::read(executable).unwrap(), output.stdout)
}

fn contains(program: &[u8], data: &[u8]) -> bool {
    program.windows(data.len()).any(|window| window == data)
}

#[test]
fn constants_hold_the_files() {
    let (_, output) = build(
        "\
from std.actor.webapp.assets import LIVE_JS, PHOENIX_JS, PHOENIX_LICENSE
from std.io import Partial, stdout, write_all
def main() -> Result[(), Partial]:
    mut out = stdout()
    write_all(&mut out, &PHOENIX_JS)?
    write_all(&mut out, &PHOENIX_LICENSE)?
    write_all(&mut out, &LIVE_JS)?
    Ok(())
",
    );
    assert!(output == [PHOENIX_JS, PHOENIX_LICENSE, LIVE_JS].concat());
}

#[test]
fn a_program_carries_only_the_files_it_names() {
    let (program, output) = build(
        "\
import std.actor.webapp.assets as assets
def main() -> Result[(), IoError]:
    print(assets.LIVE_JS.len())?
    Ok(())
",
    );
    assert_eq!(output, format!("{}\n", LIVE_JS.len()).as_bytes());
    assert!(!contains(&program, &PHOENIX_JS[..200]));
    assert!(!contains(&program, &PHOENIX_LICENSE[..200]));
}

#[test]
fn a_page_without_the_client_does_not_carry_it() {
    let (program, _) = build(
        "\
import std.actor.webapp.page
def main() -> Result[(), std.actor.webapp.page.PageError]:
    shell = std.actor.webapp.page.shell(\"en\")?
    drop(shell.render(\"t\", \"b\")?)
    Ok(())
",
    );
    assert!(!contains(&program, &PHOENIX_JS[..200]));
    assert!(!contains(&program, &LIVE_JS[..200]));
}

#[test]
fn a_shell_serves_and_loads_the_client() {
    let output = support::run_file_stdout(
        r#"
import std.actor.webapp.page
import std.bytes
import std.http
from std.actor.webapp.page import PageError
from std.http import Header, RequestHead

def main() -> Result[(), AllocError | IoError | PageError | std.bytes.BytesError]:
    mut shell = std.actor.webapp.page.shell("en")?
    mut assets = std.actor.webapp.page.assets()?
    # A refused socket adds nothing, so the call can be repeated.
    print(str.repr(shell.add_client(&mut assets, "https://x.test/socket"))?)?
    shell.add_client(&mut assets, "/socket")?
    shell.add_script("/chat.js")?
    print(shell.render("t", "b")?.to_text()?)?
    for path in ["/phoenix.js", "/live.js", "/chat.js"]?:
        head = RequestHead("GET", path, 1, [Header("Host", "x")]?)
        print(path, assets.answer(&head, &std.http.request_target(&head).unwrap())?.is_some())?
    print(str.repr(shell.add_client(&mut assets, "/socket"))?)?
    Ok(())
"#,
    );
    let scripts: Vec<_> = output.lines().filter(|l| l.contains("<script")).collect();
    assert_eq!(
        scripts,
        [
            r#"<script defer src="/phoenix.js"></script>"#,
            r#"<script defer src="/live.js" data-socket="/socket"></script>"#,
            r#"<script defer src="/chat.js"></script>"#,
        ]
    );
    assert!(output.contains("InvalidUrl"), "{output}");
    assert!(
        output.contains("/phoenix.js True\n/live.js True\n/chat.js False"),
        "{output}"
    );
    assert!(output.contains("DuplicateAsset"), "{output}");
}

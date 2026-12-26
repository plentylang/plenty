//! The browser files of `std.actor.webapp.assets`, which the compiler embeds.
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

//! Developer driver only. A successful check includes ordinary Plenty's
//! type, ownership, borrow and worker checks on the rewritten program.
use std::path::Path;
use std::process::ExitCode;

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut options = plenty::CompileOptions::default();
    if args.first().is_some_and(|arg| arg == "--fast-compile") {
        options.optimize = false;
        args.remove(0);
    }
    if args.first().is_some_and(|arg| arg == "--no-strip") {
        options.strip = false;
        args.remove(0);
    }
    let specialize = !args.first().is_some_and(|arg| arg == "--shared");
    if !specialize {
        args.remove(0);
    }
    let bulk = !args.first().is_some_and(|arg| arg == "--retain-scratch");
    if !bulk {
        args.remove(0);
    }
    let graph = if args.len() >= 2 && args[0] == "--package-graph" {
        args.remove(0);
        Some(plenty::project::SourceGraph::read(Path::new(
            &args.remove(0),
        ))?)
    } else {
        None
    };
    let (source, output) = match args.as_slice() {
        [flag, file] if flag == "--check" => (file, None),
        [file, flag, output] if flag == "-o" => (file, Some(Path::new(output))),
        _ => return Err("usage: scoped_alloc [--fast-compile] [--no-strip] [--shared] [--retain-scratch] [--package-graph GRAPH] (--check FILE | FILE -o OUT)".into()),
    };
    plenty::scoped_alloc_spike(
        Path::new(source),
        graph.as_ref(),
        output,
        &options,
        specialize,
        bulk,
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

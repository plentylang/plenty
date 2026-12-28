//! Run an uncached native application and compare successful runs.
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::error::Error;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "plenty profile FILE -o REPORT [--baseline JSON] [--test-hooks] [-- ARGS...]";
const METRICS: [&str; 5] = [
    "allocations",
    "requested_bytes",
    "failed_allocations",
    "text_copies",
    "copied_bytes",
];
type Counts = [u64; METRICS.len()];

fn add(destination: &mut Counts, source: Counts) -> Result<()> {
    for (count, value) in destination.iter_mut().zip(source) {
        *count = count.checked_add(value).ok_or("profile totals overflow")?;
    }
    Ok(())
}

fn read_u64(data: &mut &[u8]) -> Result<u64> {
    let mut bytes = [0; 8];
    data.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

fn fields(counts: Counts) -> BTreeMap<&'static str, u64> {
    METRICS.into_iter().zip(counts).collect()
}

fn report(mut data: &[u8]) -> Result<(Value, Counts)> {
    // A generic or inlined operation can contribute multiple records for
    // the same source position. Runtime hash order and addresses are private.
    let mut sites = BTreeMap::<&str, Counts>::new();
    let mut totals = Counts::default();
    while !data.is_empty() {
        let length = usize::try_from(read_u64(&mut data)?)?;
        let location = std::str::from_utf8(data.split_off(..length).ok_or("truncated profile")?)?;
        let mut counts = Counts::default();
        for count in &mut counts {
            *count = read_u64(&mut data)?;
        }
        add(sites.entry(location).or_default(), counts)?;
        add(&mut totals, counts)?;
    }
    if !sites.contains_key("<runtime>") {
        return Err("missing runtime profile".into());
    }
    let sites: BTreeMap<_, _> = sites
        .into_iter()
        .map(|(key, row)| (key, fields(row)))
        .collect();
    Ok((
        json!({
            "version": 1,
            "target": crate::native_target(),
            "sites": sites,
            "totals": fields(totals),
        }),
        totals,
    ))
}

fn baseline(path: &str) -> Result<Counts> {
    let profile: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if profile["version"] != 1 || profile["target"] != crate::native_target() {
        return Err("incompatible profile baseline version or target".into());
    }
    let sites = profile["sites"]
        .as_object()
        .ok_or("invalid baseline sites")?;
    let mut totals = Counts::default();
    for row in sites.values() {
        let mut counts = Counts::default();
        for (count, metric) in counts.iter_mut().zip(METRICS) {
            *count = row[metric].as_u64().ok_or("invalid baseline counter")?;
        }
        add(&mut totals, counts)?;
    }
    if !sites.contains_key("<runtime>") || profile["totals"] != json!(fields(totals)) {
        return Err("invalid baseline totals".into());
    }
    Ok(totals)
}

/// CLI entry point for `plenty profile`.
pub fn profile_application(args: &[String]) -> Result<ExitCode> {
    if matches!(args, [flag] if flag == "-h" || flag == "--help") {
        println!(
            "Usage: {USAGE}\nRun FILE on Linux and save allocation and text-copy counts to a new JSON file.\nWith --baseline, exit 2 if any total increases."
        );
        return Ok(ExitCode::SUCCESS);
    }
    let (flags, arguments) = match args.iter().position(|arg| arg == "--") {
        Some(i) => (&args[..i], &args[i + 1..]),
        None => (args, &[][..]),
    };
    let (mut file, mut output, mut prior) = (None, None, None);
    let mut hooks = false;
    let mut flags = flags.iter().map(String::as_str);
    while let Some(arg) = flags.next() {
        match arg {
            "-o" if output.is_none() => output = Some(flags.next().ok_or(USAGE)?),
            "--baseline" if prior.is_none() => prior = Some(flags.next().ok_or(USAGE)?),
            "--test-hooks" if !hooks => hooks = true,
            name if !name.starts_with('-') && file.is_none() => file = Some(name),
            _ => return Err(format!("unexpected argument {arg:?}\nUsage: {USAGE}").into()),
        }
    }
    let file = Path::new(file.ok_or(USAGE)?);
    let output = Path::new(output.ok_or(USAGE)?);
    let prior = prior.map(baseline).transpose()?;
    if output.try_exists()? {
        return Err(format!("profile output {} already exists", output.display()).into());
    }
    let mut saved = tempfile::NamedTempFile::new_in(output.parent().unwrap_or(Path::new(".")))?;
    let workspace = tempfile::tempdir()?;
    let executable = workspace.path().join("program");
    let data = workspace.path().join("counters");
    crate::codegen::compile_for_profile(file, &executable, hooks)?;
    let status = Command::new(executable)
        .env("PLENTY_PROFILE_DATA", &data)
        .args(arguments)
        .status()?;
    if !status.success() {
        return Ok(crate::project::exit_code(status));
    }
    let (profile, totals) = report(&std::fs::read(data)?)?;
    serde_json::to_writer_pretty(&mut saved, &profile)?;
    writeln!(saved)?;
    saved.persist_noclobber(output)?;
    let mut code = ExitCode::SUCCESS;
    if let Some(prior) = prior {
        for ((metric, before), after) in METRICS.into_iter().zip(prior).zip(totals) {
            if after > before {
                eprintln!("profile regression: {metric} increased from {before} to {after}");
                code = ExitCode::from(2);
            }
        }
    }
    Ok(code)
}

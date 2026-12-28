//! Native property tests. Every probe has its own process and scratch space.
//! Only the generated harness can identify an assertion returned by a test.
//! Its heading (site and explanation) identifies the failure, while printed
//! operands are expected to change as the input shrinks.
use super::{Ending, Result, Running, TestCase, TestOptions, write_atomically};
use crate::frontend::{ASSERTION, DISCARDED};
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const VERSION: u64 = 1;
const DRAW_LIMIT: usize = 256; // Also checked by std.test.Trial.between.
const SHRINK_LIMIT: usize = 128;
const FILE_LIMIT: u64 = 65536;
type Draw = [i64; 3]; // low, exclusive high, value

pub(super) enum Plan {
    Generate(std::ops::RangeInclusive<u64>),
    Replay(Saved),
}

impl Plan {
    pub(super) fn from_options(options: &TestOptions) -> Result<Option<Self>> {
        if options.trials.is_none() && options.replay.is_none() {
            return Ok(None);
        }
        if options.list || options.no_capture {
            return Err("--trials and --replay require captured test execution".into());
        }
        if let Some(path) = &options.replay {
            if options.seed.is_some() || options.trials.is_some() || !options.filters.is_empty() {
                return Err(
                    "--replay selects its own test and seed, omit filters, --seed and --trials"
                        .into(),
                );
            }
            return Ok(Some(Self::Replay(Saved::read(path).map_err(|e| {
                format!("invalid replay {}: {e}", path.display())
            })?)));
        }
        let first = options.seed.unwrap_or_default();
        let last = first
            .checked_add(options.trials.unwrap().get() - 1)
            .ok_or("--trials seed range exceeds u64")?;
        Ok(Some(Self::Generate(first..=last)))
    }
}

pub(super) struct Saved {
    pub(super) package: String,
    pub(super) test: String,
    seed: u64,
    assertion: String,
    choices: Vec<Draw>,
}

fn read_limited(file: std::fs::File) -> Result<String> {
    let mut text = String::new();
    file.take(FILE_LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > FILE_LIMIT {
        return Err("file exceeds 64 KiB".into());
    }
    Ok(text)
}

impl Saved {
    fn read(path: &Path) -> Result<Self> {
        let data: Value = serde_json::from_str(&read_limited(std::fs::File::open(path)?)?)?;
        if data["version"].as_u64() != Some(VERSION) {
            return Err("missing or unsupported version".into());
        }
        let field = |key: &str| {
            data[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .ok_or_else(|| format!("missing or invalid {key}"))
        };
        let choices: Vec<Draw> = serde_json::from_value(data["choices"].clone())?;
        if !(1..=DRAW_LIMIT).contains(&choices.len())
            || choices
                .iter()
                .any(|&[lo, hi, value]| !(lo..hi).contains(&value))
        {
            return Err("invalid draw count, bounds or value".into());
        }
        let assertion = field("assertion")?;
        if assertion.contains('\n') || !is_heading(&assertion) {
            return Err("invalid assertion heading".into());
        }
        Ok(Self {
            package: field("package")?,
            test: field("test")?,
            seed: data["seed"].as_u64().ok_or("missing or invalid seed")?,
            assertion,
            choices,
        })
    }

    fn write(&self, path: &Path) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&json!({
            "version": VERSION, "package": self.package, "test": self.test,
            "seed": self.seed, "assertion": self.assertion, "choices": self.choices,
        }))?;
        if bytes.len() as u64 > FILE_LIMIT {
            return Err("replay exceeds 64 KiB".into());
        }
        std::fs::create_dir_all(path.parent().unwrap())?;
        write_atomically(path, &bytes)?;
        let path = path.to_string_lossy();
        if path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
        {
            println!("replay: plenty test --replay {path}");
        } else {
            println!(
                "replay: plenty test --replay '{}'",
                path.replace('\'', "'\\''")
            );
        }
        Ok(())
    }
}

struct Outcome {
    ending: Ending,
    output: String,
    choices: Vec<Draw>,
}

// A formatted operand may contain the assertion delimiter itself. Require
// the unindented source location that std.test prints before the message.
fn is_heading(line: &str) -> bool {
    let Some((location, _)) = line.split_once(": assertion failed: ") else {
        return false;
    };
    let mut parts = location.rsplitn(3, ':');
    !line.starts_with(' ')
        && parts.next().is_some_and(|s| s.parse::<u64>().is_ok())
        && parts.next().is_some_and(|s| s.parse::<u64>().is_ok())
        && parts
            .next()
            .is_some_and(|s| crate::source_path::is_source(Path::new(s)))
}

impl Outcome {
    fn code(&self) -> Option<i32> {
        match self.ending {
            Ending::Exited(status) => status.code(),
            Ending::TimedOut(_) => None,
        }
    }

    fn assertion(&self) -> Option<&str> {
        if self.code() != Some(ASSERTION) {
            return None;
        }
        self.output.lines().rev().find(|line| is_heading(line))
    }

    fn reproduces(&self, saved: &Saved) -> bool {
        self.choices == saved.choices && self.assertion() == Some(&saved.assertion)
    }

    fn reason(&self) -> String {
        match self.code() {
            Some(ASSERTION) => "assertion failed".into(),
            Some(DISCARDED) => "discarded".into(),
            _ => self.ending.reason(true).unwrap_or_else(|| "passed".into()),
        }
    }
}

pub(super) struct Runner<'a> {
    pub(super) case: &'a TestCase,
    pub(super) package: &'a str,
    pub(super) directory: &'a Path,
    pub(super) executable: &'a Path,
    pub(super) timeout: Option<Duration>,
    pub(super) replay_dir: std::path::PathBuf,
}

impl Runner<'_> {
    fn probe(&self, seed: u64, choices: &[Draw]) -> Result<Outcome> {
        let scratch = tempfile::Builder::new()
            .prefix("plenty-test-run-")
            .tempdir()?;
        let path = scratch.path().join("draws");
        let mut command =
            self.case
                .command(self.executable, self.directory, scratch.path(), Some(seed));
        command.arg("--trial").env("PLENTY_TEST_TRACE", &path);
        if !choices.is_empty() {
            let input = choices
                .iter()
                .map(|[lo, hi, value]| format!("{lo} {hi} {value}"))
                .collect::<Vec<_>>()
                .join(",");
            command.env("PLENTY_TEST_CHOICES", input);
        }
        let mut process = Running::start(0, command, false)?;
        let ending = loop {
            if let Some(ending) = process.poll(self.timeout)? {
                break ending;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let mut draws = vec![];
        // A killed process may leave a partial record. It can never qualify
        // as a matching assertion, so retain the original exit reason.
        if matches!(ending, Ending::Exited(status) if status.code() == Some(ASSERTION)) {
            match std::fs::File::open(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                file => {
                    for line in read_limited(file?)?.lines() {
                        let fields: Vec<i64> = line
                            .split(' ')
                            .map(str::parse)
                            .collect::<std::result::Result<_, _>>()?;
                        let draw: Draw = fields.try_into().map_err(|_| "invalid trial trace")?;
                        if draws.len() == DRAW_LIMIT || !(draw[0]..draw[1]).contains(&draw[2]) {
                            return Err("invalid trial trace".into());
                        }
                        draws.push(draw);
                    }
                }
            }
        }
        Ok(Outcome {
            ending,
            output: String::from_utf8_lossy(&process.captured()?).into_owned(),
            choices: draws,
        })
    }

    pub(super) fn run(&self, plan: Plan) -> Result<bool> {
        let name = &self.case.name;
        let seeds = match plan {
            Plan::Generate(seeds) => seeds,
            Plan::Replay(saved) => {
                let result = self.probe(saved.seed, &saved.choices)?;
                if result.reproduces(&saved) {
                    println!(
                        "test {name} ... FAILED (reproduced assertion, seed {})",
                        saved.seed
                    );
                } else {
                    println!("test {name} ... replay mismatch ({})", result.reason());
                    println!(
                        "expected {} draws and {}",
                        saved.choices.len(),
                        saved.assertion
                    );
                    if result.code() == Some(ASSERTION) && result.choices != saved.choices {
                        println!("draws changed: observed {:?}", result.choices);
                    }
                }
                print!("{}", result.output);
                return Ok(false);
            }
        };
        let mut passed = 0u64;
        let mut discarded = 0u64;
        for seed in seeds {
            let result = self.probe(seed, &[])?;
            match result.code() {
                Some(0) => passed += 1,
                Some(DISCARDED) => discarded += 1,
                _ => {
                    println!(
                        "test {name} ... FAILED ({}, seed {seed}, {passed} passed, {discarded} discarded)",
                        result.reason()
                    );
                    if let Some(assertion) = result.assertion()
                        && !result.choices.is_empty()
                    {
                        let saved = Saved {
                            package: self.package.into(),
                            test: name.clone(),
                            seed,
                            assertion: assertion.into(),
                            choices: result.choices.clone(),
                        };
                        self.shrink(saved, result)?;
                    } else {
                        print!("{}", result.output);
                    }
                    return Ok(false);
                }
            }
        }
        let status = if passed == 0 {
            "FAILED (all trials discarded)"
        } else {
            "ok"
        };
        println!("test {name} ... {status} ({passed} passed, {discarded} discarded)");
        Ok(passed != 0)
    }

    fn shrink(&self, mut saved: Saved, mut best: Outcome) -> Result<()> {
        let values = |draws: &[Draw]| draws.iter().map(|d| d[2]).collect::<Vec<_>>();
        println!("original choices: {:?}", values(&saved.choices));
        let mut probes = 0;
        // Visit coordinates in order. Try the in-range value nearest zero,
        // then bisect towards it. i128 covers distances across both i64 ends.
        'draw: for index in 0..saved.choices.len() {
            let [lo, hi, value] = saved.choices[index];
            let mut good = i128::from(value);
            let nearest = i128::from(0.clamp(lo, hi - 1));
            let mut target = nearest;
            let mut candidate = target;
            while candidate != good && probes < SHRINK_LIMIT {
                probes += 1;
                saved.choices[index][2] = candidate as i64;
                let outcome = self.probe(saved.seed, &saved.choices)?;
                if outcome.reproduces(&saved) {
                    best = outcome;
                    good = candidate;
                } else {
                    saved.choices[index][2] = good as i64;
                    target = candidate;
                    if outcome.code().is_none() || outcome.code() == Some(1) {
                        println!("shrink candidate rejected: {}", outcome.reason());
                        if matches!(outcome.ending, Ending::TimedOut(_)) {
                            break 'draw;
                        }
                    }
                }
                // Properties need not be monotone (e.g. exact multiples of
                // the page size pass). Try one step from zero explicitly.
                candidate = if candidate == nearest {
                    nearest + (good - nearest).signum()
                } else {
                    good + (target - good) / 2
                };
            }
        }
        println!(
            "shrunk choices: {:?} ({probes} probes)",
            values(&saved.choices)
        );
        print!("{}", best.output);
        let path = self
            .replay_dir
            .join(self.executable.file_name().unwrap())
            .join(format!("{}.json", self.case.function.as_ref().unwrap()));
        saved.write(&path)
    }
}

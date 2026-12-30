//! Executable size budgets and per-module linking (issue #502). Programs link
//! the runtime with `--gc-sections`, and each standard module reaches its
//! native code only through its own entry symbols, so a program carries only
//! the native code it calls. These tests fail when a change breaks that.
#![cfg(target_os = "linux")]

mod support;

use object::{Object, ObjectSection, ObjectSegment, ObjectSymbol, SymbolKind};
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;
use std::process::Command;

const EMPTY: &str = "def main() -> ():\n    pass\n";
const HELLO: &str =
    "def main() -> Result[(), AllocError | IoError]:\n    print(\"hello\")?\n    Ok(())\n";

/// Largest stripped file and `.text` section, in bytes, for small programs,
/// as `(name, source, file budget, .text budget)`.
///
/// Measured on 2026-10-31 at `b49d0c26` on x86-64 Linux. Release and test
/// compilers give the same executables, since the runtime archive is always
/// built at opt-level 2. The `runtime-checks` feature, which CI's
/// `--all-features` suite enables, links a runtime with allocation accounting.
/// CI runs only the checked budgets, and its runners produce larger files than
/// a local Fedora build for the same `.text`:
///
/// | Program | File | `.text` | File, checked | `.text`, checked | File, checked, CI |
/// |---|---:|---:|---:|---:|---:|
/// | empty | 51,504 | 23,969 | 56,488 | 27,425 | 59,232 |
/// | hello | 121,952 | 75,281 | 129,848 | 81,569 | 138,288 |
///
/// After the shared Linux signal/context port at `7d1e3080`, default x86
/// measurements with mold 2.40.4 on 2026-10-30 are empty 52,568/24,689 and
/// hello 120,848/74,417 (file/`.text`). The pool measurements below set the
/// current x86 caps.
///
/// Since the first measurement (2026-10-26, `89e5f826`: hello 122,064 file and
/// 75,953 `.text`, checked, locally), checked hello grew by 5.6 KB of `.text`:
/// about 3 KB for per-actor heaps (the allocator wrappers and `Heap::take`)
/// and about 3 KB for printing (slice views, `Bytes` literals, and narrow
/// integer formatting that `render` reaches from every `print`).
///
/// The small-block pool (issue #814) adds about 3.2 KB of code, reached from
/// the global allocator. Measured on 2026-11-08 at the merge of `main` into
/// `claude/issue-814`, with mold 2.40.4 (file/`.text`): default empty
/// 58,248/28,513 and hello 138,520/84,497; checked empty 63,104/32,129 and
/// hello 146,512/91,009. Every x86 cap is reset to about 13% above these. The
/// checked file caps also add the CI file excess in the table above (2.7 KB
/// for empty, 8.4 KB for hello). ARM was not remeasured for the pool.
///
/// Each budget allows about 13% growth over the largest measurement. Raise one
/// only as a deliberate, reviewed change that records the new measurement here
/// and explains it.
#[cfg(all(target_arch = "x86_64", not(feature = "runtime-checks")))]
const BUDGETS: [(&str, &str, u64, u64); 2] = [
    ("empty", EMPTY, 66_000, 32_500),
    ("hello", HELLO, 157_000, 95_500),
];
#[cfg(all(target_arch = "x86_64", feature = "runtime-checks"))]
const BUDGETS: [(&str, &str, u64, u64); 2] = [
    ("empty", EMPTY, 74_500, 36_500),
    ("hello", HELLO, 175_500, 103_000),
];

/// ARM budgets are measured separately: fixed-width instructions, native
/// startup objects and linker layout differ from x86. Measured on 2026-10-30
/// at `7d1e3080`, in the ARM guest with Debian GCC 14.2/GNU ld 2.44 and mold
/// 3.0.0. Both use their native 64-KiB LOAD alignment; no page-size override.
///
/// | Runtime | Program | GNU file | GNU `.text` | mold file | mold `.text` |
/// |---|---|---:|---:|---:|---:|
/// | default | empty | 68,400 | 28,240 | 53,616 | 24,912 |
/// | default | hello | 133,952 | 71,848 | 120,280 | 68,512 |
/// | checked | empty | 68,464 | 31,644 | 58,888 | 28,304 |
/// | checked | hello | 199,552 | 78,616 | 129,048 | 75,328 |
///
/// The original limits allow about 13% above the larger GNU/mold measurement.
/// Keep native page alignment rather than shrinking files with a 4-KiB override.
/// The checked GNU hello crosses a 64-KiB layout boundary; the separate
/// `.text` limit still bounds code growth independently of that padding.
///
/// Checked ARM `.text` was remeasured at `6a466afb` (release 0.8.29, run
/// 43647440161) using the retained release ELFs: empty 35,380, hello 89,116;
/// file sizes 200,544 and 266,096. The pinned glibc 2.28 image uses Rust 1.99.0
/// and GNU ld 2.41. These code sizes are 3,664/6,304 bytes above the same
/// image's `68736d5d` measurements below. The small-block pool reset only x86
/// caps, leaving ARM caps based on pre-pool code. The accumulated growth now
/// exceeds checked hello's old 88,900-byte cap (issue #982); this is not ELF
/// segment padding. Reset only the measured checked `.text` caps to about 13%
/// above this release. Default runtime sizes were not remeasured; their caps
/// and all file caps are unchanged. This is a new baseline, not an attribution
/// of the full growth to the pool or a native compact-linker remeasurement.
#[cfg(all(target_arch = "aarch64", not(feature = "runtime-checks")))]
const BUDGETS: [(&str, &str, u64, u64); 2] = [
    ("empty", EMPTY, 77_500, 32_000),
    ("hello", HELLO, 151_500, 81_500),
];

#[cfg(all(target_arch = "aarch64", feature = "runtime-checks"))]
const BUDGETS: [(&str, &str, u64, u64); 2] = [
    ("empty", EMPTY, 77_500, 40_000),
    ("hello", HELLO, 225_500, 101_000),
];

/// The pinned ARM glibc 2.28 image's GNU ld 2.41 separates header R, RX,
/// rodata R and RW LOAD segments at 64-KiB boundaries. The compact budgets
/// above were measured with linkers that combine the read-only segments.
/// Reproduced at 68736d5d on 2026-11-02 using the pinned release image:
/// checked empty 200,536/31,716 and hello 266,088/82,812 (file/`.text`);
/// default empty 200,472/28,308 and hello 266,024/76,028.
/// CI measured 200,488/31,716 and 266,040/82,812; the 48-byte file difference
/// is outside `.text`. Allow 13% on the separated layout's file sizes only;
/// compact layouts and every `.text` cap are unaffected by this adjustment.
fn file_budget_for_layout(file: &object::File<'_>, name: &str, compact: u64) -> u64 {
    if file.architecture() != object::Architecture::Aarch64 {
        return compact;
    }
    let mut code_seen = false;
    for segment in file.segments() {
        let object::SegmentFlags::Elf { p_type, p_flags } = segment.flags() else {
            continue;
        };
        if p_type != object::elf::PT_LOAD {
            continue;
        }
        if p_flags & object::elf::PF_X == object::elf::PF_X {
            code_seen = true;
        } else if code_seen && p_flags == object::elf::PF_R && segment.align() == 65536 {
            return match name {
                "empty" => 227_000,
                "hello" => 301_000,
                _ => compact,
            };
        }
    }
    compact
}

#[test]
fn separated_file_budgets_require_arm_readonly_loads_after_code() {
    // Minimal ELF program headers exercise budget selection independently of
    // the host linker. No section payloads or executable code are needed.
    fn elf(machine: u16, flags: &[u32], alignment: u64) -> Vec<u8> {
        let mut bytes = vec![0; 64 + flags.len() * 56];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&machine.to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
        bytes[52..54].copy_from_slice(&64u16.to_le_bytes());
        bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
        bytes[56..58].copy_from_slice(&(flags.len() as u16).to_le_bytes());
        for (index, flags) in flags.iter().enumerate() {
            let header = &mut bytes[64 + index * 56..64 + (index + 1) * 56];
            header[..4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
            header[4..8].copy_from_slice(&flags.to_le_bytes());
            header[48..56].copy_from_slice(&alignment.to_le_bytes());
        }
        bytes
    }
    // Flags: R=4, RX=5, RW=6. Keep x86, compact and other-alignment caps.
    for (machine, flags, alignment, separated) in [
        (183, &[4, 5, 4, 6][..], 65536, true),
        (183, &[4, 5, 6][..], 65536, false),
        (183, &[4, 5, 4, 6][..], 4096, false),
        (183, &[4, 6][..], 65536, false),
        (62, &[4, 5, 4, 6][..], 65536, false),
    ] {
        let data = elf(machine, flags, alignment);
        let file = object::File::parse(&*data).unwrap();
        assert_eq!(
            file_budget_for_layout(&file, "empty", 77_500),
            if separated { 227_000 } else { 77_500 }
        );
        assert_eq!(
            file_budget_for_layout(&file, "hello", 225_500),
            if separated { 301_000 } else { 225_500 }
        );
        assert_eq!(file_budget_for_layout(&file, "other", 123), 123);
    }
}

#[test]
fn small_programs_stay_within_size_budgets() {
    let artifact_root = std::env::var_os("PLENTY_SIZE_ARTIFACT_DIR");
    let mut over = Vec::new();
    for (name, source, file_budget, text_budget) in BUDGETS {
        over.extend(measure_program(
            name,
            source,
            file_budget,
            text_budget,
            artifact_root.as_deref().map(Path::new),
        ));
    }
    assert!(
        over.is_empty(),
        "{}\nsee BUDGETS in tests/test_executable_size.rs",
        over.join("\n")
    );
}

// Issue #601 lost the failing runner ELF when its temporary directory dropped.
// Keep evidence before asserting, without changing the measured link options.
fn measure_program(
    name: &str,
    source: &str,
    file_budget: u64,
    text_budget: u64,
    artifact_root: Option<&Path>,
) -> Vec<String> {
    let prefix = format!("plenty-size-{name}-");
    let mut builder = tempfile::Builder::new();
    builder.prefix(&prefix);
    let dir = match artifact_root {
        Some(root) => {
            std::fs::create_dir_all(root).unwrap();
            builder.tempdir_in(root).unwrap()
        }
        None => builder.tempdir().unwrap(),
    };
    let executable = support::compile_file(dir.path(), source);
    let data = std::fs::read(&executable).unwrap();
    let file = object::File::parse(&*data).unwrap();
    let file_budget = file_budget_for_layout(&file, name, file_budget);
    let text = file.section_by_name(".text").unwrap().size();
    let size = data.len() as u64;
    eprintln!("{name}: file {size} (budget {file_budget}), .text {text} (budget {text_budget})");
    let mut over = Vec::new();
    if size > file_budget {
        over.push(format!("{name}: file {size} bytes > budget {file_budget}"));
    }
    if text > text_budget {
        over.push(format!("{name}: .text {text} bytes > budget {text_budget}"));
    }
    if !over.is_empty() || artifact_root.is_some() {
        // Keep the measured ELF before collecting diagnostics: a missing tool
        // or a report-writing failure must not destroy the primary evidence.
        let directory = dir.keep();
        eprintln!("{name}: size evidence retained at {}", directory.display());
        if !over.is_empty() {
            over.push(format!("{name}: size evidence: {}", directory.display()));
        }
        let mut report = format!(
            "program: {name}\narchitecture: {}\nruntime-checks: {}\nfile: {size} (budget {file_budget})\n.text: {text} (budget {text_budget})\n",
            std::env::consts::ARCH,
            cfg!(feature = "runtime-checks"),
        );
        writeln!(
            report,
            "\nSegments (file offset/size, memory address/size, alignment, flags):"
        )
        .unwrap();
        for segment in file.segments() {
            writeln!(
                report,
                "{:x?} {:#x}/{:#x} {:#x} {:?}",
                segment.file_range(),
                segment.address(),
                segment.size(),
                segment.align(),
                segment.flags()
            )
            .unwrap();
        }
        writeln!(
            report,
            "\nSections (name, file offset/size, memory size, alignment, flags):"
        )
        .unwrap();
        for section in file.sections() {
            writeln!(
                report,
                "{} {:x?} {:#x} {:#x} {:?}",
                section.name().unwrap_or("<invalid name>"),
                section.file_range(),
                section.size(),
                section.align(),
                section.flags()
            )
            .unwrap();
        }
        if let Some(comment) = file.section_by_name(".comment") {
            writeln!(
                report,
                "\nELF producer comments: {}",
                String::from_utf8_lossy(comment.data().unwrap()).replace('\0', "\n")
            )
            .unwrap();
        }
        // Candidate versions are context, not proof of which linker ran;
        // mold and lld record their actual versions in the ELF producer comment.
        for (program, args) in [
            ("git", &["rev-parse", "HEAD"][..]),
            ("rustc", &["-Vv"]),
            ("cc", &["--version"]),
            ("cc", &["-print-prog-name=ld"]),
            ("mold", &["--version"]),
            ("ld.lld", &["--version"]),
            ("ld", &["--version"]),
        ] {
            writeln!(report, "\n$ {program} {}", args.join(" ")).unwrap();
            match Command::new(program).args(args).output() {
                Ok(output) => {
                    writeln!(
                        report,
                        "status: {}\n{}{}",
                        output.status,
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    )
                    .unwrap();
                }
                Err(error) => writeln!(report, "unavailable: {error}").unwrap(),
            }
        }
        for variable in ["COMPILER_PATH", "PLENTY_LINKER_THREADS"] {
            writeln!(report, "{variable}: {:?}", std::env::var_os(variable)).unwrap();
        }
        std::fs::write(directory.join("layout.txt"), report).unwrap();
    }
    over
}

#[test]
fn size_evidence_preserves_the_measured_elf_and_source() {
    let root = tempfile::tempdir().unwrap();
    // Exercise both a real exceeded budget and CI's passing-baseline capture.
    for budget in [0, u64::MAX] {
        let over = measure_program("empty", EMPTY, budget, budget, Some(root.path()));
        assert_eq!(over.is_empty(), budget != 0);
    }
    let samples: Vec<_> = std::fs::read_dir(root.path()).unwrap().collect();
    assert_eq!(samples.len(), 2);
    for sample in samples {
        let directory = sample.unwrap().path();
        assert_eq!(
            std::fs::read_to_string(directory.join("main.plenty")).unwrap(),
            EMPTY
        );
        let data = std::fs::read(directory.join("program")).unwrap();
        let file = object::File::parse(&*data).unwrap();
        let text = file.section_by_name(".text").unwrap().size();
        let report = std::fs::read_to_string(directory.join("layout.txt")).unwrap();
        assert!(report.contains(&format!("file: {} (budget", data.len())));
        assert!(report.contains(&format!(".text: {text} (budget")));
        assert!(report.contains("Segments (file offset/size"));
        assert!(report.contains("Sections (name, file offset/size"));
        assert!(report.contains("$ cc --version"));
        assert!(
            Command::new(directory.join("program"))
                .status()
                .unwrap()
                .success()
        );
    }
}

#[test]
fn library_symbols_ignore_instantiating_crates() {
    for symbol in [
        "_RINvNtCsjv3H08wFURA_4core9panicking13assert_failedjjECsaOydOzhlvhC_7zlib_rs",
        "_RINvNtCsjv3H08wFURA_4core9panicking13assert_failedjjECsaOydOzhlvhC_7zlib_rs$got",
        "_RNvXs1g_NtCsjv3H08wFURA_4core3fmtRjNtB6_5Debug3fmtCsaOydOzhlvhC_7zlib_rs",
    ] {
        assert!(
            !support::symbol_mentions_library(symbol, "zlib_rs"),
            "{symbol}"
        );
    }
    for (symbol, library) in [
        ("_RNvC7zlib_rs7deflate", "zlib_rs"),
        ("_RNvC7zlib_rs7deflate$got", "zlib_rs"),
        ("_ZN7zlib_rs7deflate17h0123456789abcdefE", "zlib_rs"),
        ("sqlite3_open_v2", "sqlite3_"),
        ("ring_core_0_17_14_sha256_block_data_order", "ring_core_"),
    ] {
        assert!(
            support::symbol_mentions_library(symbol, library),
            "{symbol}"
        );
    }
}

/// Evidence that a module's native code is linked.
enum Pattern {
    /// Runtime operation entries `plenty_op_<N>` for these `N`.
    Operations(Range<u32>),
    /// A runtime entry symbol, such as a facility dispatcher.
    Entry(&'static str),
    /// Part of every symbol name of a vendored library.
    Library(&'static str),
}

impl Pattern {
    fn matches(&self, symbol: &str) -> bool {
        match self {
            Pattern::Operations(range) => support::operation_in(symbol, range.clone()),
            Pattern::Entry(name) => symbol == *name,
            Pattern::Library(part) => support::symbol_mentions_library(symbol, part),
        }
    }

    fn describe(&self) -> String {
        match self {
            Pattern::Operations(range) => format!("plenty_op_{}..{}", range.start, range.end),
            Pattern::Entry(name) | Pattern::Library(name) => (*name).to_owned(),
        }
    }
}

/// A standard module with runtime native code, a program that uses it, and
/// the symbols that prove its code is linked. A new native wrapper adds a row
/// (see the native-wrapper checklist in
/// book/src/proposals/standard-library-scope.md).
struct NativeModule {
    module: &'static str,
    program: &'static str,
    patterns: &'static [Pattern],
}

const NATIVE_MODULES: &[NativeModule] = &[
    NativeModule {
        module: "std.io",
        program: r#"import std.io as io
import std.path as paths
from std.io import StreamError

def main() -> Result[(), IoError | StreamError]:
    mut file = io.open_path(&paths.from_text("/dev/null")?, "r")?
    file.close()?
    Ok(())
"#,
        patterns: &[Pattern::Operations(515..516)],
    },
    NativeModule {
        module: "std.cli.progress",
        program: r#"import std.cli.progress as progress
from std.cli.progress import ProgressError
def main() -> Result[(), ProgressError]:
    mut bar = progress.bar(1u64)
    bar.advance()?
    bar.finish()?
    Ok(())
"#,
        patterns: &[Pattern::Operations(511..512)],
    },
    NativeModule {
        module: "std.crypto",
        program: r#"import std.bytes
import std.crypto
from std.bytes import BytesError
from std.crypto import CryptoError

def main() -> Result[(), CryptoError | BytesError | AllocError | IoError]:
    print(std.crypto.sha256(&std.bytes.empty()?)?.len())?
    Ok(())
"#,
        // sha2's block function.
        patterns: &[
            Pattern::Operations(300..320),
            Pattern::Library("compress256"),
        ],
    },
    NativeModule {
        module: "std.crypto keys",
        program: r#"import std.bytes
import std.crypto
from std.bytes import BytesError
from std.crypto import AdvancedError

def main() -> Result[(), AdvancedError | BytesError | AllocError | IoError]:
    print(std.crypto.p256_public_key_from_point(&std.bytes.empty()?).is_err())?
    Ok(())
"#,
        patterns: &[Pattern::Operations(340..349)],
    },
    NativeModule {
        module: "std.compress",
        program: r#"import std.bytes
import std.compress
from std.bytes import BytesError
from std.compress import CompressError, Format

def main() -> Result[(), CompressError | BytesError | AllocError | IoError]:
    print(std.compress.compress(Format.Gzip, &std.bytes.empty()?, 6)?.len())?
    Ok(())
"#,
        patterns: &[Pattern::Operations(320..340), Pattern::Library("zlib_rs")],
    },
    NativeModule {
        module: "std.db.sqlite",
        program: r#"import std.db.sqlite
from std.db.sqlite import DbError

def main() -> Result[(), DbError]:
    mut db = std.db.sqlite.memory(4096)?
    db.execute("SELECT 1")?
    Ok(())
"#,
        patterns: &[Pattern::Operations(440..470), Pattern::Library("sqlite3_")],
    },
    NativeModule {
        module: "std.db.kv",
        program: r#"import std.db.kv
from std.db.kv import KvError

def main() -> Result[(), KvError]:
    mut store = std.db.kv.memory()?
    store.close()?
    Ok(())
"#,
        patterns: &[Pattern::Operations(440..470), Pattern::Library("sqlite3_")],
    },
    NativeModule {
        module: "std.tls",
        program: r#"import std.tls
from std.tls import TlsError

def main() -> Result[(), TlsError]:
    roots = std.tls.system_roots()?
    _config = std.tls.client_config(&roots)?
    Ok(())
"#,
        patterns: &[
            Pattern::Operations(470..500),
            Pattern::Library("rustls"),
            Pattern::Library("ring_core_"),
        ],
    },
    NativeModule {
        module: "std.net",
        program: r#"import std.net
from std.net import NetError

def main() -> Result[(), NetError]:
    _listener = std.net.listen(&std.net.loopback_v4(0u16), 1)?
    Ok(())
"#,
        patterns: &[Pattern::Operations(410..440)],
    },
    NativeModule {
        module: "std.process",
        program: r#"import std.process

def main() -> Result[(), IoError]:
    _child = std.process.command("true")?.spawn()?
    Ok(())
"#,
        patterns: &[Pattern::Operations(193..200), Pattern::Operations(228..230)],
    },
    NativeModule {
        module: "std.fs",
        program: r#"import std.fs
import std.path

def main() -> Result[(), IoError]:
    _metadata = std.fs.metadata(&std.path.from_text(".")?)?
    Ok(())
"#,
        patterns: &[Pattern::Operations(150..165)],
    },
    NativeModule {
        module: "std.fs.watch",
        program: r#"import std.fs.watch
def main() -> Result[(), std.fs.watch.WatchError]:
    _watcher = std.fs.watch.watcher()?
    Ok(())
"#,
        patterns: &[Pattern::Operations(512..515)],
    },
    NativeModule {
        module: "std.regex",
        program: r#"import std.regex
from std.regex import RegexError

def main() -> Result[(), RegexError | AllocError | IoError]:
    pattern = std.regex.compile("\\w+", &std.regex.limits())?
    print(pattern.is_match("hi")?)?
    Ok(())
"#,
        patterns: &[Pattern::Operations(360..366)],
    },
    NativeModule {
        module: "std.signal",
        program: r#"import std.signal
from std.signal import SignalError

def main() -> Result[(), SignalError]:
    _signals = std.signal.listen()?
    Ok(())
"#,
        patterns: &[Pattern::Operations(500..501)],
    },
    NativeModule {
        module: "std.time",
        program: r#"import std.time

def main() -> ():
    _now = std.time.monotonic_now()
    _wall = std.time.wall_now()
"#,
        patterns: &[
            Pattern::Operations(184..188),
            Pattern::Entry("plenty_monotonic"),
        ],
    },
    NativeModule {
        module: "std.sync",
        program: r#"from std.sync import CancellationToken

def main() -> Result[(), AllocError]:
    token = CancellationToken()?
    token.cancel()
    Ok(())
"#,
        patterns: &[Pattern::Entry("plenty_control")],
    },
    NativeModule {
        module: "std.concurrent",
        program: r#"from std.concurrent import PoolError, ThreadPoolExecutor

def main() -> Result[(), PoolError]:
    with ThreadPoolExecutor(1, 1)? as pool:
        pool.shutdown()
    Ok(())
"#,
        patterns: &[Pattern::Entry("plenty_executor")],
    },
    NativeModule {
        module: "std.channel",
        program: r#"from std.channel import channel

def main() -> Result[(), AllocError]:
    _sender, _receiver = channel[i64](2)?
    Ok(())
"#,
        patterns: &[Pattern::Entry("plenty_channel")],
    },
    NativeModule {
        module: "std.net.pool",
        program: r#"import std.net.pool
from std.net.pool import LeaseError

def main() -> Result[(), LeaseError | IoError]:
    pool = std.net.pool.create(std.net.pool.config("127.0.0.1", 1u16)?)?
    print(pool.stats().idle)?
    Ok(())
"#,
        patterns: &[Pattern::Operations(770..786)],
    },
];

/// Function symbols of `source` compiled with its symbol table. Functions
/// only: the linker also keeps a file symbol for every archive member it
/// opened, and mold names each GOT entry `NAME$got`.
fn functions(source: &str) -> Vec<String> {
    let (_dir, executable) = support::build_unstripped(source);
    let data = std::fs::read(&executable).unwrap();
    let file = object::File::parse(&*data).unwrap();
    file.symbols()
        .filter(|symbol| symbol.kind() == SymbolKind::Text)
        .filter_map(|symbol| symbol.name().ok().map(str::to_owned))
        .collect()
}

/// For each module whose symbols `functions` contains, the module and up to
/// three of those symbols.
fn linked_modules(functions: &[String]) -> Vec<(&'static str, Vec<&str>)> {
    NATIVE_MODULES
        .iter()
        .filter_map(|row| {
            let found: Vec<_> = functions
                .iter()
                .filter(|name| row.patterns.iter().any(|pattern| pattern.matches(name)))
                .take(3)
                .map(String::as_str)
                .collect();
            (!found.is_empty()).then_some((row.module, found))
        })
        .collect()
}

#[test]
fn monotonic_clock_alone_skips_the_time_dispatcher() {
    let linked = functions(
        r#"import std.time

def main() -> ():
    _now = std.time.monotonic_now()
"#,
    );
    assert!(linked.iter().any(|name| name == "plenty_monotonic"));
    assert!(
        !linked
            .iter()
            .any(|name| support::operation_in(name, 184..188))
    );
}

/// Hello links no module's native code, and each module's program links its
/// own: every pattern in its row matches at least one function.
#[test]
fn programs_link_only_the_native_modules_they_call() {
    let hello = functions(HELLO);
    let mut failures: Vec<_> = linked_modules(&hello)
        .into_iter()
        .map(|(module, symbols)| format!("hello links {module} {symbols:?}"))
        .collect();
    for row in NATIVE_MODULES {
        let linked = functions(row.program);
        for pattern in row.patterns {
            if !linked.iter().any(|name| pattern.matches(name)) {
                failures.push(format!(
                    "{} program links no {}",
                    row.module,
                    pattern.describe()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Importing a module, even one that imports native-backed modules, links
/// none of their code: only calls do.
#[test]
fn importing_a_module_links_no_native_code() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let mut modules = Vec::new();
    let mut pending = vec![root.join("std")];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "plenty") {
                let name = path.strip_prefix(&root).unwrap().with_extension("");
                modules.push(name.to_str().unwrap().replace('/', "."));
            }
        }
    }
    modules.sort();
    assert!(modules.len() > 30 && modules.contains(&"std.tls".to_owned()));
    let mut found = Vec::new();
    for module in &modules {
        let linked = functions(&format!("import {module}\n{HELLO}"));
        for (native, symbols) in linked_modules(&linked) {
            found.push((module.as_str(), native, format!("{symbols:?}")));
        }
    }
    let unexpected: Vec<_> = found
        .iter()
        .map(|(module, native, symbols)| format!("importing {module} links {native} {symbols}"))
        .collect();
    assert!(unexpected.is_empty(), "{}", unexpected.join("\n"));
}

/// A standard destructor links only when a live body arms its class (issue
/// #506). Naming the type in a live signature emits its descriptor, without
/// the hook, since no instance can exist.
#[test]
fn a_standard_destructor_links_only_when_its_class_is_constructed() {
    const DESTRUCTOR: &str = "__plenty_class_std.tempfile.TemporaryDirectory.__del__";
    const REMOVAL: &str = "std.fs.delete_directory_contents";
    let has = |functions: &[String], part: &str| functions.iter().any(|name| name.contains(part));
    let named = functions(&format!(
        "import std.tempfile\ndef take(directory: std.tempfile.TemporaryDirectory) -> ():\n    drop(directory)\n{HELLO}"
    ));
    assert!(
        !has(&named, DESTRUCTOR) && !has(&named, REMOVAL),
        "{named:?}"
    );
    assert!(
        linked_modules(&named).is_empty(),
        "{:?}",
        linked_modules(&named)
    );
    let constructed = functions(
        "import std.tempfile\nimport std.fs\ndef main() -> Result[(), std.fs.FsError]:\n    directory = std.tempfile.directory()?\n    drop(directory)\n    Ok(())\n",
    );
    assert!(has(&constructed, DESTRUCTOR) && has(&constructed, REMOVAL));
}

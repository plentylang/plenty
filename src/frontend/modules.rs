//! Source loading, explicit name binding, and module privacy before lowering.
//!
//! The backend still consumes one program. Qualified declaration keys retain
//! nominal identity while aliases only affect the names visible in each source.
use super::ide::Find;
use super::*;
use std::path::{Path, PathBuf};

pub(super) mod harness;
mod help;
pub use help::standard_declarations;
pub(crate) mod inputs;
pub(super) mod scoped;

/// Toolchain sources have stable identities and resolve strictly below the
/// installed `stdlib/` root rather than user search paths.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ModuleSource {
    File(PathBuf),
    Standard(&'static str),
}

struct StandardModule {
    name: &'static str,
    /// Relative paths below `stdlib/`, in concatenation order. Empty for
    /// compiler-provided concurrency modules (`std.thread`, `std.channel`,
    /// `std.concurrent`).
    files: &'static [&'static str],
    /// Test-only source appended (or used when `files` is empty) in `#[cfg(test)]`.
    #[cfg(test)]
    test_append: &'static str,
}

macro_rules! std_mod {
    ($name:literal, [$($file:literal),* $(,)?]) => {
        StandardModule {
            name: $name,
            files: &[$($file),*],
            #[cfg(test)]
            test_append: "",
        }
    };
    ($name:literal, [$($file:literal),* $(,)?], test_append: $extra:expr) => {
        StandardModule {
            name: $name,
            files: &[$($file),*],
            #[cfg(test)]
            test_append: $extra,
        }
    };
}

/// Every importable standard module, with its unbundled source path(s) below
/// `stdlib/`. Concurrency modules are compiler-provided and have no Plenty
/// source. Order is the order the unknown-module diagnostic lists them.
const STANDARD_MODULES: &[StandardModule] = &[
    std_mod!(
        "std.gui.retained.iced.shader",
        ["std/gui/retained/iced/shader.plentyi"]
    ),
    std_mod!("std.gui.retained.iced", ["std/gui/retained/iced.plentyi"]),
    std_mod!("std.gui.immediate.egui", ["std/gui/immediate/egui.plentyi"]),
    std_mod!("std.linalg", ["std/linalg.plentyi"]),
    std_mod!("std.dataframe", ["std/dataframe.plentyi"]),
    std_mod!("std.bigint", ["std/bigint.plentyi"]),
    std_mod!("std.math", ["std/math.plenty"]),
    std_mod!("std.complex", ["std/complex.plenty"]),
    std_mod!("std.decimal", ["std/decimal.plenty"]),
    std_mod!("std.units", ["std/units.plenty"]),
    std_mod!("std.units.catalogue", ["std/units/catalogue.plenty"]),
    std_mod!(
        "std.plot",
        [
            "std/plot.plenty",
            "internal/plot_records.plenty",
            "internal/plot_colours.plenty",
            "internal/plot_metrics.plenty",
            "internal/plot_stats.plenty",
            "internal/plot_themes.plenty",
            "internal/plot_font_data.plenty",
            "internal/plot_font.plenty",
            "internal/plot_raster.plenty",
            "internal/plot_prepare_m2.plenty",
            "internal/plot_render.plenty",
            "internal/plot_render_png.plenty",
        ]
    ),
    std_mod!("std.plot.dataframe", ["std/plot/dataframe.plenty"]),
    #[cfg(test)]
    std_mod!(
        "std.actor",
        ["std/actor.plenty"],
        test_append: concat!(
            include_str!("../../tests/fixtures/actor/blocking_worker/private.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/private.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/run_barrier.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/home_ready.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/child_handoff.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/child_exit.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/handler_spawn.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/requests.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/readiness.plenty"),
            include_str!("../../tests/fixtures/actor/stage_control/shutdown.plenty"),
            include_str!("../../tests/fixtures/actor/worker_lifetime/private.plenty"),
            include_str!("../../tests/fixtures/actor/root_start/private.plenty"),
            include_str!("../../tests/fixtures/actor/tcp_handoff/private.plenty"),
            include_str!("../../tests/fixtures/actor/http_parallel/stage.plenty"),
            include_str!("../../tests/fixtures/actor/tls_child_handoff/private.plenty"),
            include_str!("../../tests/fixtures/actor/pinned_dns/private.plenty"),
            include_str!("../../tests/fixtures/actor/tcp_write_pressure/private.plenty"),
            include_str!("../../tests/fixtures/actor/counter_publication/private.plenty"),
            include_str!("../../tests/fixtures/actor/parallel_controller/private.plenty")
        )
    ),
    #[cfg(not(test))]
    std_mod!("std.actor", ["std/actor.plenty"]),
    std_mod!("std.actor.net", ["std/actor/net.plenty"]),
    std_mod!("std.actor.pubsub", ["std/actor/pubsub.plenty"]),
    std_mod!("std.actor.tls", ["std/actor/tls.plenty"]),
    std_mod!("std.actor.webapp", ["std/actor/webapp.plenty"]),
    std_mod!("std.actor.webapp.live", ["std/actor/webapp/live.plenty"]),
    std_mod!(
        "std.actor.webapp.origin",
        ["std/actor/webapp/origin.plenty"]
    ),
    std_mod!("std.actor.webapp.page", ["std/actor/webapp/page.plenty"]),
    std_mod!(
        "std.actor.webapp.presence",
        ["std/actor/webapp/presence.plenty"]
    ),
    std_mod!("std.actor.webapp.reply", ["std/actor/webapp/reply.plenty"]),
    std_mod!("std.actor.webapp.site", ["std/actor/webapp/site.plenty"]),
    std_mod!(
        "std.actor.webapp.session",
        ["std/actor/webapp/session.plenty"]
    ),
    std_mod!("std.actor.webapp.token", ["std/actor/webapp/token.plenty"]),
    #[cfg(test)]
    std_mod!(
        "std.actor.http.server",
        ["std/actor/http/server.plenty", "internal/actor_http_workers.plenty"],
        test_append: include_str!("../../tests/fixtures/actor/http_parallel/driver.plenty")
    ),
    #[cfg(not(test))]
    std_mod!(
        "std.actor.http.server",
        [
            "std/actor/http/server.plenty",
            "internal/actor_http_workers.plenty"
        ]
    ),
    std_mod!(
        "std.actor.webapp.assets",
        ["std/actor/webapp/assets.plenty"]
    ),
    std_mod!("std.actor.blocking", ["std/actor/blocking.plentyi"]),
    std_mod!(
        "std.actor.webapp.operator",
        ["std/actor/webapp/operator.plenty"]
    ),
    std_mod!(
        "std.actor.webapp.stderr",
        ["std/actor/webapp/stderr.plentyi"]
    ),
    std_mod!("std.actor.webapp.wire", ["std/actor/webapp/wire.plenty"]),
    std_mod!("std.simd", ["std/simd.plenty"]),
    std_mod!("std.fs.lock", ["std/fs/lock.plenty"]),
    std_mod!("std.fs", ["std/fs.plenty"]),
    std_mod!("std.fs.dirs", ["std/fs/dirs.plenty"]),
    std_mod!("std.fs.watch", ["std/fs/watch.plenty"]),
    std_mod!("std.path", ["std/path.plenty"]),
    std_mod!("std.deque", ["std/deque.plenty"]),
    std_mod!("std.alloc", ["std/alloc.plentyi"]),
    std_mod!("std.experimental.alloc", ["std/experimental/alloc.plentyi"]),
    std_mod!("std.cache.lru", ["std/cache/lru.plenty"]),
    std_mod!("std.error", ["std/error.plenty"]),
    std_mod!("std.bytes", ["std/bytes.plenty"]),
    std_mod!("std.time", ["std/time.plenty"]),
    std_mod!("std.cli", ["std/cli.plenty"]),
    std_mod!("std.cli.ansi", ["std/cli/ansi.plenty"]),
    std_mod!("std.cli.fileinput", ["std/cli/fileinput.plenty"]),
    std_mod!("std.cli.progress", ["std/cli/progress.plenty"]),
    std_mod!("std.text", ["std/text.plenty"]),
    std_mod!("std.template", ["std/template.plenty"]),
    std_mod!("std.diff", ["std/diff.plenty"]),
    std_mod!("std.fmt", ["std/fmt.plenty"]),
    std_mod!("std.report", ["std/report.plenty"]),
    std_mod!("std.unicode", ["std/unicode.plenty"]),
    std_mod!("std.thread", []),
    std_mod!("std.channel", []),
    std_mod!("std.concurrent", []),
    std_mod!("std.sync", ["std/sync.plenty"]),
    std_mod!("std.atomic", ["std/atomic.plenty"]),
    std_mod!("std.io", ["std/io.plenty"]),
    std_mod!("std.io.typed", ["std/io/typed.plenty"]),
    std_mod!("std.encoding", ["std/encoding.plenty"]),
    std_mod!("std.collections", ["std/collections.plenty"]),
    std_mod!("std.url", ["std/url.plenty"]),
    std_mod!("std.uuid", ["std/uuid.plenty"]),
    std_mod!("std.mime", ["std/mime.plenty"]),
    std_mod!("std.sketch", ["std/sketch.plenty"]),
    std_mod!("std.sketch.xor", ["std/sketch/xor.plenty"]),
    std_mod!("std.sketch.cuckoo", ["std/sketch/cuckoo.plenty"]),
    std_mod!("std.csv", ["std/csv.plenty"]),
    std_mod!("std.random", ["std/random.plenty"]),
    std_mod!("std.stat", ["std/stat.plenty"]),
    std_mod!("std.numeric", ["std/numeric.plenty"]),
    std_mod!("std.numeric.special", ["std/numeric/special.plenty"]),
    std_mod!("std.numeric.optimize", ["std/numeric/optimize.plenty"]),
    std_mod!("std.numeric.integrate", ["std/numeric/integrate.plenty"]),
    std_mod!(
        "std.numeric.differentiate",
        ["std/numeric/differentiate.plenty"]
    ),
    std_mod!(
        "std.numeric.interpolate",
        ["std/numeric/interpolate.plenty"]
    ),
    std_mod!("std.numeric.fft", ["std/numeric/fft.plenty"]),
    std_mod!("std.graph", ["std/graph.plenty"]),
    std_mod!("std.secrets", ["std/secrets.plenty"]),
    std_mod!("std.crypto", ["std/crypto.plenty"]),
    std_mod!("std.compress", ["std/compress.plenty"]),
    std_mod!("std.archive", ["std/archive.plenty"]),
    std_mod!("std.image", ["std/image.plenty"]),
    std_mod!("std.regex", ["std/regex.plenty"]),
    std_mod!("std.serial", ["std/serial.plenty"]),
    std_mod!("std.json", ["std/json.plenty"]),
    std_mod!("std.jwt", ["std/jwt.plenty"]),
    std_mod!("std.log", ["std/log.plenty"]),
    std_mod!("std.xml", ["std/xml.plenty"]),
    std_mod!("std.toml", ["std/toml.plenty"]),
    std_mod!("std.markdown", ["std/markdown.plenty"]),
    std_mod!("std.env", ["std/env.plenty"]),
    std_mod!("std.process", ["std/process.plenty"]),
    std_mod!("std.signal", ["std/signal.plenty"]),
    std_mod!("std.order", ["std/order.plenty"]),
    std_mod!("std.shlex", ["std/shlex.plenty"]),
    std_mod!("std.system", ["std/system.plenty"]),
    std_mod!("std.ready", ["std/ready.plenty"]),
    std_mod!("std.net", ["std/net.plenty"]),
    #[cfg(test)]
    std_mod!(
        "std.net.pool",
        ["std/net/pool.plenty"],
        test_append: include_str!("../../tests/fixtures/pool/arena/private.plenty")
    ),
    #[cfg(not(test))]
    std_mod!("std.net.pool", ["std/net/pool.plenty"]),
    std_mod!("std.net.transport", ["std/net/transport.plenty"]),
    std_mod!("std.tls", ["std/tls.plenty"]),
    std_mod!("std.http", ["std/http.plenty"]),
    std_mod!("std.http.decoder", ["std/http/decoder.plenty"]),
    std_mod!("std.http.server", ["std/http/server.plenty"]),
    std_mod!("std.http.tls", ["std/http/tls.plenty"]),
    std_mod!("std.http.body", ["std/http/body.plenty"]),
    std_mod!("std.http.typed", ["std/http/typed.plenty"]),
    std_mod!("std.http.cookie", ["std/http/cookie.plenty"]),
    std_mod!("std.http.routes", ["std/http/routes.plenty"]),
    std_mod!("std.http.proxy", ["std/http/proxy.plenty"]),
    std_mod!("std.http.files", ["std/http/files.plenty"]),
    std_mod!("std.http.client", ["std/http/client.plenty"]),
    std_mod!("std.http.https", ["std/http/https.plenty"]),
    std_mod!(
        "std.http.websocket.session",
        ["std/http/websocket/session.plenty"]
    ),
    std_mod!("std.http.websocket", ["std/http/websocket.plenty"]),
    std_mod!("std.http.sse", ["std/http/sse.plenty"]),
    std_mod!("std.http.wss", ["std/http/wss.plenty"]),
    std_mod!("std.db.sqlite", ["std/db/sqlite.plenty"]),
    std_mod!("std.db.sqlite.rows", ["std/db/sqlite/rows.plenty"]),
    std_mod!("std.db.kv", ["std/db/kv.plenty"]),
    std_mod!("std.test", ["std/test.plenty"]),
    #[cfg(test)]
    std_mod!(
        "std.test.arithmetic",
        [],
        test_append: include_str!("checked/test_arithmetic.plenty")
    ),
    std_mod!("std.tempfile", ["std/tempfile.plenty"]),
];

/// Files that `include_str` and `include_bytes` may read in standard modules:
/// the module, the path as it writes it, and the path relative to `stdlib/`.
const STANDARD_FILES: &[(&str, &str, &str)] = &[
    (
        "std.actor.webapp.assets",
        "assets/phoenix.min.js",
        "std/actor/webapp/assets/phoenix.min.js",
    ),
    (
        "std.actor.webapp.assets",
        "assets/phoenix-LICENSE.md",
        "std/actor/webapp/assets/phoenix-LICENSE.md",
    ),
    (
        "std.actor.webapp.assets",
        "assets/live.js",
        "std/actor/webapp/assets/live.js",
    ),
];

/// Parts of other standard modules that need a module of their own, such as
/// for trusted C declarations. They have no reference page, so neither the
/// editor's catalogue nor diagnostics offer them.
const INTERNAL_MODULES: &[&str] = &["std.actor.webapp.operator", "std.actor.webapp.stderr"];

/// The names of the standard modules that programs are meant to import.
fn public_modules() -> impl Iterator<Item = &'static str> {
    STANDARD_MODULES
        .iter()
        .map(|module| module.name)
        .filter(|name| !INTERNAL_MODULES.contains(name))
}

fn find_standard_module(name: &str) -> Option<&'static StandardModule> {
    STANDARD_MODULES.iter().find(|module| module.name == name)
}

fn read_standard_part(root: &Path, relative: &str) -> Result<(PathBuf, String)> {
    let path = root.join(relative);
    if super::ide::active() {
        let overlay = path
            .canonicalize()
            .ok()
            .and_then(|canonical| super::ide::overlay(&canonical))
            .or_else(|| super::ide::overlay(&path));
        if let Some(text) = overlay {
            return Ok((path, text));
        }
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("reading standard library file {}: {e}", path.display()))?;
    Ok((path, text))
}

type StandardSource = (String, Vec<(&'static str, Vec<u8>)>);

fn read_standard_with_files(name: &str) -> Result<StandardSource> {
    let module = find_standard_module(name).expect("validated standard module");
    let mut combined = String::new();
    let mut files = Vec::with_capacity(module.files.len());
    if !module.files.is_empty() {
        let root = crate::sysroot::stdlib_dir()?;
        for &relative in module.files {
            let (_path, text) = read_standard_part(&root, relative)?;
            files.push((relative, text.as_bytes().to_vec()));
            combined.push_str(&text);
            if !text.is_empty() && !combined.ends_with('\n') && module.files.len() > 1 {
                combined.push('\n');
            }
        }
    }
    #[cfg(test)]
    if !module.test_append.is_empty() {
        combined.push_str(module.test_append);
    }
    Ok((combined, files))
}

/// If `path` is a file belonging to the installed standard library, return its
/// standard module name and its path relative to `stdlib/`.
pub(super) fn standard_module_for_path(path: &Path) -> Option<(&'static str, &'static str)> {
    let root = crate::sysroot::stdlib_dir().ok()?;
    let canonical_root = root.canonicalize().unwrap_or(root);
    let canonical_path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let relative = canonical_path.strip_prefix(&canonical_root).ok()?;
    let relative = relative.to_string_lossy().replace('\\', "/");
    for module in STANDARD_MODULES {
        for &file in module.files {
            if file == relative {
                return Some((module.name, file));
            }
        }
    }
    None
}

/// If `path` belongs to a standard library module, return its `File::Standard`
/// identity (shared across all parts of a multi-part standard module).
pub(super) fn standard_file_for_path(path: &Path) -> Option<super::ide::File> {
    let (module_name, _) = standard_module_for_path(path)?;
    Some(super::ide::File::Standard(
        ModuleSource::Standard(module_name)
            .path()
            .to_string_lossy()
            .into_owned(),
    ))
}

/// Map a 1-based line in a `File::Standard(standard_path)` back to the real
/// file on disk under `stdlib/` and its 1-based local line.
pub(super) fn standard_location_to_disk(
    standard_path: &str,
    line: u32,
    overlay: Option<&HashMap<PathBuf, String>>,
) -> Option<(PathBuf, u32)> {
    let root = crate::sysroot::stdlib_dir().ok()?;
    let module = STANDARD_MODULES
        .iter()
        .find(|m| ModuleSource::Standard(m.name).path().to_string_lossy() == standard_path)?;
    if module.files.is_empty() {
        return None;
    }
    if module.files.len() == 1 {
        return Some((root.join(module.files[0]), line));
    }
    let mut remaining = line;
    for (index, &relative) in module.files.iter().enumerate() {
        let path = root.join(relative);
        let text = overlay
            .and_then(|map| {
                path.canonicalize()
                    .ok()
                    .and_then(|c| map.get(&c))
                    .or_else(|| map.get(&path))
                    .cloned()
            })
            .or_else(|| std::fs::read_to_string(&path).ok())?;
        let lines = text.bytes().filter(|&b| b == b'\n').count() as u32
            + u32::from(!text.ends_with('\n') && !text.is_empty());
        let is_last = index + 1 == module.files.len();
        if remaining <= lines || is_last {
            return Some((path, remaining.max(1)));
        }
        remaining -= lines;
    }
    None
}

/// Map a real file path under `stdlib/` and a 1-based local line to its
/// `File::Standard` identity and combined 1-based line.
pub(super) fn disk_location_to_standard(
    path: &Path,
    local_line: u32,
    overlay: Option<&HashMap<PathBuf, String>>,
) -> Option<(super::ide::File, u32)> {
    let (module_name, target_rel) = standard_module_for_path(path)?;
    let module = find_standard_module(module_name)?;
    let standard_file = super::ide::File::Standard(
        ModuleSource::Standard(module_name)
            .path()
            .to_string_lossy()
            .into_owned(),
    );
    if module.files.len() <= 1 {
        return Some((standard_file, local_line));
    }
    let root = crate::sysroot::stdlib_dir().ok()?;
    let mut offset = 0u32;
    for &relative in module.files {
        if relative == target_rel {
            return Some((standard_file, offset + local_line));
        }
        let part_path = root.join(relative);
        let text = overlay
            .and_then(|map| {
                part_path
                    .canonicalize()
                    .ok()
                    .and_then(|c| map.get(&c))
                    .or_else(|| map.get(&part_path))
                    .cloned()
            })
            .or_else(|| std::fs::read_to_string(&part_path).ok())?;
        offset += text.bytes().filter(|&b| b == b'\n').count() as u32
            + u32::from(!text.ends_with('\n') && !text.is_empty());
    }
    None
}

/// Load a standard module as an editor check entry, preserving full standard
/// library identity, `.plentyi` trust, `include_bytes!` assets, and multi-part
/// internal files.
pub(super) fn load_standard_entry(name: &'static str) -> Result<Resolved> {
    let mut loader = Loader {
        packages: vec![],
        active: vec![],
        loaded: HashMap::default(),
        prefetched: HashMap::default(),
        modules: vec![],
        dependencies: vec![],
        owners: vec![],
        appendix: None,
        inputs: vec![],
        script: false,
        namespaces: Default::default(),
    };
    let (_, at) = loader.file(ModuleSource::Standard(name), 0, name.to_owned())?;
    scoped::resolve(loader, at, false, false, true)
}

impl ModuleSource {
    fn path(&self) -> PathBuf {
        match self {
            Self::File(path) => path.clone(),
            Self::Standard(name) => {
                // Engine facades and the allocator experiment use trusted C
                // declarations. The latter keeps raw storage private to std.
                let extension = if *name == "std.actor.blocking"
                    || *name == "std.actor.webapp.stderr"
                    || *name == "std.experimental.alloc"
                    || *name == "std.alloc"
                    || *name == "std.bigint"
                    || crate::toolchain::gui::Backend::for_module(name).is_some()
                    || crate::toolchain::ENGINES
                        .iter()
                        .any(|engine| engine.module == *name)
                {
                    "plentyi"
                } else {
                    "plenty"
                };
                PathBuf::from(format!("{}.{extension}", name.replace('.', "/")))
            }
        }
    }

    fn read(&self) -> Result<std::borrow::Cow<'static, str>> {
        match self {
            Self::Standard(name) => Ok(std::borrow::Cow::Owned(read_standard_with_files(name)?.0)),
            Self::File(path) if super::ide::active() => match super::ide::overlay(path) {
                Some(text) => Ok(std::borrow::Cow::Owned(text)),
                None => std::fs::read_to_string(path)
                    .map(std::borrow::Cow::Owned)
                    .map_err(|e| format!("reading {}: {e}", path.display()).into()),
            },
            Self::File(path) => std::fs::read_to_string(path)
                .map(std::borrow::Cow::Owned)
                .map_err(|e| format!("reading {}: {e}", path.display()).into()),
        }
    }

    /// Rough source length hint for scheduling large standard modules first in
    /// parallel prefetch waves without adding extra filesystem stats.
    fn known_len(&self) -> usize {
        match self {
            Self::Standard(
                "std.plot"
                | "std.actor"
                | "std.markdown"
                | "std.template"
                | "std.bigint"
                | "std.regex"
                | "std.toml"
                | "std.json"
                | "std.actor.http.server",
            ) => 100_000,
            Self::Standard(_) => 10_000,
            Self::File(_) => 0,
        }
    }
}

/// Every public standard module's name, in diagnostic order, with the unqualified
/// names the compiler provides for it beside its Plenty source.
pub(super) fn standard_modules() -> Vec<(&'static str, Vec<&'static str>)> {
    public_modules()
        .map(|name| {
            let provided = facility_exports(name)
                .iter()
                .map(|export| export.rsplit('.').next().unwrap_or(export))
                .collect();
            (name, provided)
        })
        .collect()
}

/// These exports are identities, not wrapper functions: lexical task scopes,
/// owned jobs, and wait diagnostics must reach the existing builtin lowering.
fn facility_exports(module: &str) -> &'static [&'static str] {
    match module {
        "std.alloc" => &["IndexError"],
        "std.thread" => &["spawn", "ThreadError", "SpawnError"],
        "std.channel" => &[
            "channel",
            "Sender",
            "Receiver",
            "SendError",
            "RecvError",
            "SendTimeoutError",
            "RecvTimeoutError",
            "Selected",
            "SelectError",
            "select_recv",
            "select_recv_nowait",
            "select_recv_timeout",
            "select_recv_timeout_ms",
        ],
        "std.concurrent" => &[
            "ThreadPoolExecutor",
            "Future",
            "PoolError",
            "SubmitError",
            "FutureError",
            "PoolMapError",
            "ParallelError",
            "Submitter",
        ],
        "std.sync" => &["CancellationToken"],
        // Qualified so that the names resolve only through an import.
        "std.atomic" => &[crate::atomic::ATOMIC, crate::atomic::FENCE],
        _ => &[],
    }
}

#[derive(Clone)]
pub(super) struct Import {
    at: Token,
    /// The bound name as written: the alias, or else the item or module path.
    binding_at: Token,
    module: String,
    item: Option<String>,
    binding: String,
}

#[derive(Default)]
struct Module {
    name: String,
    facility_exports: &'static [&'static str],
    actor_blocking_consumer: bool,
    /// A compiler-owned HTTP source alone may use the pinned actor controller.
    http_worker_consumer: Option<super::lexer::FileId>,
    functions: Vec<Function>,
    constants: HashSet<String>,
    declarations: Vec<TypeAlias>,
    enums: Vec<enums::EnumDecl>,
    classes: Vec<classes::ClassDecl>,
    protocols: Vec<protocols::Protocol>,
    imports: Vec<Import>,
    /// The last entries are dependencies whose bindings are installed by a statement.
    block_import_count: usize,
    exports: HashSet<String>,
    /// `include_str`/`include_bytes` constants whose file the loader has not
    /// read yet.
    embeds: Vec<Embed>,
    /// Skip the call graph scan for ordinary modules with no selection names.
    mentions_selection: bool,
    /// Whether the module has slice syntax.
    slices: bool,
    /// See `Parser::byte_methods`.
    byte_methods: bool,
    parallel_merge: bool,
    /// See `Parser::mentions_bytes`.
    mentions_bytes: bool,
    decimal_literals: bool,
    serial: HashSet<String>,
}

/// A constant initialized by `include_str("path")` or `include_bytes("path")`.
struct Embed {
    at: Token,
    /// Index of the constant's getter in `Module::functions`, set when the
    /// getter is added.
    function: usize,
    path: String,
    text: bool,
}

pub(super) struct Access {
    owner: Option<Arc<str>>,
    public: bool,
}

#[derive(Default)]
pub(super) struct AccessMap {
    http_worker_consumer: Option<super::lexer::FileId>,
    members: HashMap<(String, String), Access>,
    types: HashMap<String, Access>,
    enums: HashSet<String>,
    protocols: HashSet<String>,
    pub(super) arithmetic_methods: HashSet<String>,
}

pub(super) struct Resolved {
    pub(super) warnings: Vec<crate::diagnostic::Warning>,
    pub(super) standard_sources: HashSet<Arc<str>>,
    pub(super) source_paths: Vec<PathBuf>,
    pub(super) source_root: Option<PathBuf>,
    pub(super) functions: Vec<Function>,
    pub(super) declarations: Vec<TypeAlias>,
    pub(super) enums: Vec<enums::EnumDecl>,
    pub(super) classes: Vec<classes::ClassDecl>,
    pub(super) protocols: Vec<protocols::Protocol>,
    pub(super) access: AccessMap,
    pub(super) public_api: Vec<TypeRef>,
    pub(super) dimension_names: dimension_diagnostics::Names,
    pub(super) at: Token,
    pub(super) require_main: bool,
    /// What the program depends on outside the compiler, for the program
    /// cache; empty for a single source.
    pub(super) inputs: inputs::Inputs,
}

fn qualified(module: &str, name: &str) -> String {
    if module.is_empty() {
        name.into()
    } else {
        format!("{module}.{name}")
    }
}

/// `qualified` in place: a root-module name is already its own symbol.
fn qualify(module: &str, name: &mut String) {
    if !module.is_empty() {
        *name = format!("{module}.{name}");
    }
}

fn numeric_type_name(name: &str) -> bool {
    matches!(
        name,
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "f32" | "f64"
    )
}

impl Parser {
    /// Constants use the ordinary typed function lowering, with a
    /// compiler-only getter name. Initializers cannot execute user code:
    /// `consts::fold` replaces each with its literal value after name
    /// resolution. An `include_str`/`include_bytes` initializer is returned
    /// separately, for the loader to read relative to the source file.
    fn constant(&mut self) -> Result<(Function, Option<Embed>)> {
        let at = self.take(); // const
        let name = self.name()?;
        self.expect(":")?;
        let output = self.ty()?;
        let type_name = output.name.as_deref().unwrap_or_default();
        // `NonZero[T]`, `Positive[T]` and `NonNegative[T]` fold as `T`;
        // resolution rejects an element type the domain does not admit.
        let domain = crate::op::IntegerDomain::named(type_name).is_some()
            && matches!(output.args.as_slice(), [element]
                if element.args.is_empty()
                    && element.name.as_deref().is_some_and(numeric_type_name)
                    && !element.name.as_deref().is_some_and(|n| n.starts_with('f')));
        let quantity = type_name == "Quantity" && output.args.len() == 2;
        // Resolve scalar names after import binding so an alias can denote Decimal.
        if !domain && !quantity && !output.args.is_empty() {
            return Err(output.at.error(consts::CONSTANT_TYPES));
        }
        self.expect("=")?;
        let value = self.expr(0)?;
        let mut embed = None;
        if let Expression::Call(function, args) = &value.kind
            && let Some(text) = match function.as_str() {
                "include_str" => Some(true),
                "include_bytes" => Some(false),
                _ => None,
            }
        {
            let [argument] = args.as_slice() else {
                return Err(value
                    .at
                    .error(format!("`{function}` takes one string literal path")));
            };
            let Expression::Text(path) = &argument.kind else {
                return Err(argument
                    .at
                    .error(format!("`{function}` takes one string literal path")));
            };
            let wanted = if text { "str" } else { "bytes" };
            if type_name != wanted {
                return Err(output
                    .at
                    .error(format!("`{function}` initializes a `{wanted}` constant")));
            }
            embed = Some(Embed {
                at: value.at.clone(),
                function: 0,
                path: path.clone(),
                text,
            });
        }
        self.kind(Kind::Newline, "the end of the constant declaration")?;
        let function = self.constant_getter(at, name, output, vec![value]);
        Ok((function, embed))
    }

    /// `assert CONDITION` or `assert CONDITION, MESSAGE` at module scope: a
    /// getter-shaped declaration that `consts::fold` evaluates and removes.
    fn static_assert(&mut self, index: usize) -> Result<Function> {
        let assertion = self.static_assert_clause()?;
        let at = assertion.at;
        let mut body = vec![assertion.condition];
        if let Some(message) = assertion.message {
            body.push(message);
        }
        let output = TypeRef {
            at: at.clone(),
            name: None,
            args: vec![],
            concrete: Some(Box::new(Ty::Bool)),
            metadata: None,
        };
        Ok(self.constant_getter(
            at,
            format!("{}{index}", super::consts::ASSERT),
            output,
            body,
        ))
    }

    fn constant_getter(
        &self,
        at: Token,
        name: String,
        output: TypeRef,
        values: Vec<Expr>,
    ) -> Function {
        Function {
            once: false,
            captures: vec![],
            foreign: None,
            export: None,
            export_thread_safe: false,
            export_exact: false,
            name,
            type_params: vec![],
            at: at.clone(),
            inputs: vec![],
            defaults: vec![],
            input_at: Vec::new(),
            output,
            doc: String::new(),
            doc_at: None,
            asserts: Vec::new(),
            body: values
                .into_iter()
                .map(|value| Stmt {
                    at: at.clone(),
                    kind: Statement::Expr(value),
                })
                .collect(),
        }
    }

    fn module_path(&mut self) -> Result<String> {
        let mut path = self.name()?;
        while self.eat(".") {
            path.push('.');
            path.push_str(&self.name()?);
        }
        Ok(path)
    }

    pub(super) fn imports(&mut self) -> Result<Vec<Import>> {
        let at = self.peek().clone();
        let from = if self.eat("from") {
            let module = self.module_path()?;
            self.expect("import")?;
            Some(module)
        } else {
            self.expect("import")?;
            None
        };
        let mut imports = Vec::new();
        loop {
            let mut binding_at = self.peek().clone();
            let (module, item, default) = if let Some(module) = &from {
                let item = self.name()?;
                (module.clone(), Some(item.clone()), item)
            } else {
                let module = self.module_path()?;
                (module.clone(), None, module)
            };
            let binding = if self.eat("as") {
                binding_at = self.peek().clone();
                self.name()?
            } else {
                default
            };
            if binding.split('.').next() == Some("std") && module.split('.').next() != Some("std") {
                return Err(at.error("`std` is reserved for the toolchain standard library"));
            }
            imports.push(Import {
                at: at.clone(),
                binding_at,
                module,
                item,
                binding,
            });
            if !self.eat(",") {
                break;
            }
        }
        self.kind(Kind::Newline, "the end of the import")?;
        Ok(imports)
    }
}

/// Items buffered behind the one being parsed. The parser reads no further
/// than the first token of the next item, where it reports a missing block.
const LOOKAHEAD: usize = 1;

fn parse(source: &str, path: Option<&Path>, name: String) -> Result<(Module, Token)> {
    parse_module(source, path, name, false)
}

#[cfg_attr(feature = "profile", hotpath::measure(label = "modules::parse"))]
fn parse_module(
    source: &str,
    path: Option<&Path>,
    name: String,
    blocking_interface: bool,
) -> Result<(Module, Token)> {
    if let Some(parsed) = parse_buffered(source, path, name.clone(), LOOKAHEAD, blocking_interface)?
    {
        return Ok(parsed);
    }
    let parsed = parse_buffered(source, path, name, usize::MAX, blocking_interface)?;
    Ok(parsed.expect("a parser holding the whole module has every token"))
}

/// Parses a module while holding the tokens of only `lookahead` items past
/// the one being parsed, and the syntax tree. Returns None when the parser
/// asked for a later token: the module must then be parsed with all of them.
fn parse_buffered(
    source: &str,
    path: Option<&Path>,
    name: String,
    lookahead: usize,
    blocking_interface: bool,
) -> Result<Option<(Module, Token)>> {
    // Lexical errors are positioned in the module without its path.
    let located = |e: Box<dyn Error>| -> Box<dyn Error> {
        let Some(p) = path else {
            return e;
        };
        let mut e = Diagnostic::from_boxed(e);
        match &mut e.position {
            Some(position) if position.file.is_none() => {
                position.file = Some(p.to_string_lossy().as_ref().into());
                e
            }
            _ => format!("{}:{e}", p.display()).into(),
        }
    };
    let mut lexer = Lexer::new(source);
    let mut parser =
        Parser::new(path.map(|p| FileId::intern(&p.to_string_lossy().as_ref().into())));
    parser.standard = name.starts_with("std.");
    parser.blocking_interface = blocking_interface;
    let parsed = parse_items(&mut parser, &mut lexer, path, name, lookahead, &located);
    if parser.starved.get() {
        return Ok(None);
    }
    if parsed.is_err() {
        // A lexical error anywhere in the module is reported before any
        // syntax error, as it is when all the tokens are lexed first.
        lexer.rest().map_err(located)?;
    }
    parsed.map(|(mut module, at)| {
        module.mentions_selection = !module.name.starts_with("std.")
            && ["use", "system", "current", "scratch", "promote"]
                .iter()
                .any(|name| source.contains(name));
        Some((module, at))
    })
}

pub(super) fn parse_for_format(parser: &mut Parser, lexer: &mut Lexer, path: &Path) -> Result<()> {
    parse_items(parser, lexer, Some(path), String::new(), usize::MAX, &|e| e).map(|_| ())
}

fn parse_items(
    parser: &mut Parser,
    lexer: &mut Lexer,
    path: Option<&Path>,
    name: String,
    lookahead: usize,
    located: &dyn Fn(Box<dyn Error>) -> Box<dyn Error>,
) -> Result<(Module, Token)> {
    let mut module = Module {
        name,
        ..Module::default()
    };
    let mut declared = HashSet::default();
    loop {
        parser.fill(lexer, lookahead).map_err(located)?;
        if parser.peek().kind == Kind::Eof {
            break;
        }
        if let Some(layout) = &mut parser.layout {
            let at = &parser.tokens[parser.pos];
            layout.items.insert((at.line, at.column));
        }
        let mut items = Items {
            parser: &mut *parser,
            lexer: &mut *lexer,
            path,
            lookahead,
            located,
        };
        items.item(&mut module, &mut declared)?;
    }
    // An f-string needs `std.fmt`, as does the prelude name `FormatError` in
    // a user module. Standard modules import it explicitly.
    // std.fmt itself also uses f-strings in its entry reporter; its declarations
    // are already in scope, so importing itself would create a cycle.
    if (parser.formats && module.name != "std.fmt")
        || (parser.mentions_format_error && !module.name.starts_with("std."))
    {
        module.imports.push(Import {
            at: parser.peek().clone(),
            binding_at: parser.peek().clone(),
            module: "std.fmt".into(),
            item: None,
            binding: fstrings::FMT_BINDING.into(),
        });
    }
    // Every module has the prelude name `Order`, standard modules included.
    if parser.mentions_order && module.name != "std.order" {
        module.imports.push(Import {
            at: parser.peek().clone(),
            binding_at: parser.peek().clone(),
            module: "std.order".into(),
            item: None,
            binding: ORDER_BINDING.into(),
        });
    }
    module.block_import_count = parser.block_imports.len();
    module.imports.append(&mut parser.block_imports);
    module.decimal_literals = parser.decimal_literals;
    module.slices = parser.slices;
    module.parallel_merge = parser.parallel_merge;
    module.byte_methods = parser.byte_methods;
    module.mentions_bytes = parser.mentions_bytes;
    Ok((module, parser.peek().clone()))
}

// A compiler-only namespace cannot collide with a user import or local.
fn serial_import(module: &mut Module, at: &Token) {
    if !module
        .imports
        .iter()
        .any(|i| i.binding == serial_derive::BINDING)
    {
        module.imports.push(Import {
            at: at.clone(),
            binding_at: at.clone(),
            module: "std.serial".into(),
            item: None,
            binding: serial_derive::BINDING.into(),
        });
    }
}

/// Parsing state for module items, shared with the items of `if const`
/// branches.
struct Items<'a, 's> {
    parser: &'a mut Parser,
    lexer: &'a mut Lexer<'s>,
    path: Option<&'a Path>,
    lookahead: usize,
    located: &'a dyn Fn(Box<dyn Error>) -> Box<dyn Error>,
}

impl Items<'_, '_> {
    fn item(&mut self, module: &mut Module, declared: &mut HashSet<String>) -> Result<()> {
        let annotations = self.parser.annotations()?;
        let declaration = self.parser.pos + usize::from(self.parser.peek().is("pub"));
        let declaration = self.parser.token(declaration);
        for (at, annotation) in &annotations {
            let applies = declaration.is_some_and(|token| match annotation {
                annotations::Annotation::Arithmetic => false,
                annotations::Annotation::MayBlock => token.is("extern"),
                annotations::Annotation::ThreadSafe => token.is("extern") || token.is("export"),
                annotations::Annotation::HostCallback => token.is("extern"),
                annotations::Annotation::ThreadMovable
                | annotations::Annotation::ThreadShareable => token.is("opaque"),
                annotations::Annotation::Redacted
                | annotations::Annotation::Serial
                | annotations::Annotation::Copy => token.is("class") || token.is("enum"),
                annotations::Annotation::Coerce
                | annotations::Annotation::Newtype
                | annotations::Annotation::NoEquality
                | annotations::Annotation::ZeroTest
                | annotations::Annotation::Storage => token.is("class"),
            });
            if !applies {
                let hint = if *annotation == annotations::Annotation::ThreadSafe
                    && declaration.is_some_and(|token| token.is("opaque"))
                {
                    "; an `opaque` type takes `@thread_movable` or `@thread_shareable`"
                } else {
                    ""
                };
                return Err(at.error(format!(
                    "`@{}` applies only to {}{hint}",
                    annotation.name(),
                    annotation.targets()
                )));
            }
        }
        let redacted = annotations
            .iter()
            .any(|(_, a)| *a == annotations::Annotation::Redacted);
        if self.parser.at_const_if() {
            self.parser.depth += 1;
            let result = if self.parser.depth > MAX_NESTING {
                Err(self.parser.peek().error(NESTING))
            } else {
                self.const_items(module, declared)
            };
            self.parser.depth -= 1;
            return result;
        }
        if self.parser.peek().is("assert") {
            let f = self.parser.static_assert(module.functions.len())?;
            module.functions.push(f);
            return Ok(());
        }
        let public = self.parser.eat("pub");
        let at = self.parser.peek().clone();
        let name = if self.parser.peek().is("extern") || self.parser.peek().is("opaque") {
            if !self.path.is_some_and(crate::source_path::is_interface) {
                return Err(
                    at.error("C declarations require a trusted .plentyi or .pi interface module")
                );
            }
            if self.parser.eat("extern") {
                self.parser.expect("def")?;
                self.parser.pos -= 1;
                let mut f = self.parser.function_header(None, true, false, false)?;
                f.foreign.as_mut().expect("an extern declaration").may_block = annotations
                    .iter()
                    .any(|(_, a)| *a == annotations::Annotation::MayBlock);
                if let Some((at, _)) = annotations
                    .iter()
                    .find(|(_, a)| *a == annotations::Annotation::HostCallback)
                {
                    if annotations
                        .iter()
                        .any(|(_, a)| *a == annotations::Annotation::ThreadSafe)
                    {
                        return Err(
                            at.error("`@host_callback` and `@thread_safe` are mutually exclusive")
                        );
                    }
                    let declaration = f.foreign.as_mut().expect("an extern declaration");
                    if !matches!(declaration.target, crate::foreign::Target::Parameter(_)) {
                        return Err(at.error(
                            "`@host_callback` requires a function-address parameter target",
                        ));
                    }
                    declaration.host_callback = true;
                }
                if let Some((at, _)) = annotations
                    .iter()
                    .find(|(_, a)| *a == annotations::Annotation::ThreadSafe)
                {
                    let declaration = f.foreign.as_mut().expect("an extern declaration");
                    // The callee is chosen at run time, so the promise would
                    // cover an unknown function.
                    if matches!(declaration.target, crate::foreign::Target::Parameter(_)) {
                        return Err(at.error("`@thread_safe` requires a C symbol; a function-address call has no fixed callee to certify"));
                    }
                    declaration.thread_safe = true;
                }
                let name = f.name.clone();
                module.functions.push(f);
                name
            } else {
                self.parser.expect("opaque")?;
                let has = |wanted| annotations.iter().any(|(_, a)| *a == wanted);
                let threads = match (
                    has(annotations::Annotation::ThreadMovable),
                    has(annotations::Annotation::ThreadShareable),
                ) {
                    (true, true) => {
                        return Err(at.error(
                            "`@thread_shareable` already includes `@thread_movable`; write only `@thread_shareable`",
                        ));
                    }
                    (true, false) => crate::foreign::Threads::Movable,
                    (false, true) => crate::foreign::Threads::Shareable,
                    (false, false) => crate::foreign::Threads::None,
                };
                let name = self.parser.name()?;
                self.parser
                    .kind(Kind::Newline, "the end of the opaque pointer declaration")?;
                module.declarations.push(TypeAlias {
                    dimension: false,
                    at: at.clone(),
                    name: name.clone(),
                    target: TypeRef {
                        at: at.clone(),
                        name: None,
                        args: vec![],
                        concrete: Some(Box::new(Ty::ForeignPtr(
                            qualified(&module.name, &name).into(),
                            threads,
                        ))),
                        metadata: None,
                    },
                });
                name
            }
        } else if self.parser.eat("export") {
            self.parser.expect("def")?;
            self.parser.pos -= 1;
            let mut f = self.parser.function_header(None, false, true, false)?;
            f.export_thread_safe = annotations
                .iter()
                .any(|(_, a)| *a == annotations::Annotation::ThreadSafe);
            let name = f.name.clone();
            module.functions.push(f);
            name
        } else if self.parser.peek().is("def") {
            let f = self.parser.function()?;
            let name = f.name.clone();
            module.functions.push(f);
            name
        } else if self.parser.peek().is("const") {
            let (f, embed) = self.parser.constant()?;
            let name = f.name.clone();
            if let Some(embed) = embed {
                module.embeds.push(Embed {
                    function: module.functions.len(),
                    ..embed
                });
            }
            module.constants.insert(name.clone());
            module.functions.push(f);
            name
        } else if self.parser.peek().is("class") {
            let mut c = self.parser.class_decl()?;
            c.copy = annotations
                .iter()
                .find(|(_, a)| *a == annotations::Annotation::Copy)
                .map(|(at, _)| at.clone());
            if let Some((at, _)) = annotations
                .iter()
                .find(|(_, a)| *a == annotations::Annotation::ZeroTest)
            {
                if !self.parser.standard {
                    return Err(at.error("`@zero_test` is reserved for the standard library"));
                }
                if c.copy.is_none() || !c.type_params.is_empty() {
                    return Err(at.error("`@zero_test` requires a non-generic `@copy` class"));
                }
                c.zero_test = Some(at.clone());
            }
            if let Some((at, _)) = annotations
                .iter()
                .find(|(_, a)| *a == annotations::Annotation::Storage)
            {
                if !self.parser.standard {
                    return Err(at.error("`@storage` is reserved for the standard library"));
                }
                c.storage = Some(at.clone());
            }
            if let Some(f) = c
                .methods
                .iter()
                .find(|f| f.name == "__del__")
                .filter(|_| c.copy.is_some())
            {
                return Err(f
                    .at
                    .error("a `@copy` class cannot define `__del__`: each copy would run it"));
            }
            c.newtype = annotations
                .iter()
                .find(|(_, a)| *a == annotations::Annotation::Newtype)
                .map(|(at, _)| at.clone());
            if let Some((at, _)) = annotations
                .iter()
                .find(|(_, a)| *a == annotations::Annotation::Coerce)
            {
                if c.newtype.is_none() {
                    return Err(at.error("`@coerce` requires `@newtype`"));
                }
                c.coerce = true;
            }
            if let Some(at) = &c.newtype {
                if c.fields.len() != 1 {
                    return Err(at.error(format!(
                        "`@newtype` class `{}` must declare exactly one field, the wrapped value; it declares {}",
                        c.name,
                        c.fields.len()
                    )));
                }
                // Forwarded results are rebuilt from the wrapped value, so a
                // validating or fallible initializer would be bypassed.
                if let Some(f) = c.methods.iter().find(|f| f.name == "__init__") {
                    return Err(f.at.error(
                        "a `@newtype` class cannot define `__init__`: forwarded operators rebuild results from the wrapped value without running it",
                    ));
                }
            }
            if annotations
                .iter()
                .any(|(_, a)| *a == annotations::Annotation::Serial)
            {
                module.serial.insert(c.name.clone());
                serial_import(module, &c.at);
            } else if let Some((_, wire)) = c.wire_names.first() {
                return Err(wire.at.error(annotations::WIRE_NAME_PLACE));
            }
            c.redacted = redacted;
            c.no_equality = annotations
                .iter()
                .any(|(_, a)| *a == annotations::Annotation::NoEquality);
            let name = c.name.clone();
            module.classes.push(c);
            name
        } else if self.parser.peek().is("protocol") {
            let p = self.parser.protocol_decl()?;
            let name = p.name.clone();
            module.protocols.push(p);
            name
        } else if self.parser.peek().is("enum") {
            let mut e = self.parser.enum_decl()?;
            e.copy = annotations
                .iter()
                .find(|(_, a)| *a == annotations::Annotation::Copy)
                .map(|(at, _)| at.clone());
            if annotations
                .iter()
                .any(|(_, a)| *a == annotations::Annotation::Serial)
            {
                module.serial.insert(e.name.clone());
                serial_import(module, &e.at);
            } else if let Some((_, wire)) = e.wire_names.first() {
                return Err(wire.at.error(annotations::WIRE_NAME_PLACE));
            }
            e.redacted = redacted;
            let name = e.name.clone();
            module.enums.push(e);
            name
        } else if self.parser.peek().is("dimension") {
            let a = self.parser.dimension_decl(&module.name)?;
            let name = a.name.clone();
            module.declarations.push(a);
            name
        } else if self.parser.peek().is("type") {
            let a = self.parser.alias()?;
            let name = a.name.clone();
            module.declarations.push(a);
            name
        } else if !public && (self.parser.peek().is("import") || self.parser.peek().is("from")) {
            let imports = self.parser.imports()?;
            module.imports.extend(imports);
            return Ok(());
        } else if let Kind::Word(word) = &at.kind
            && let Some(message) = super::unused_keyword(word)
        {
            return Err(at.error(message));
        } else {
            return Err(at.error(if public {
            "pub requires a function, class, enum, type, dimension, or const declaration; re-exports are not supported"
        } else {
            "executable statements are not allowed at module scope; put them inside `def main() -> ():`"
        }));
        };
        if name == "std" {
            return Err(at.error("`std` is reserved for the toolchain standard library"));
        }
        if !declared.insert(name.clone()) && (at.is("const") || module.constants.contains(&name)) {
            return Err(at.error(format!("duplicate declaration `{name}`")));
        }
        if builtin(&name) && self.path != Some(Path::new(ARITHMETIC_ERRORS_PATH)) {
            return Err(at.error(format!(
                "cannot redefine builtin `{name}` as a type: it is a prelude name, available without an import; rename the declaration"
            )));
        }
        if public {
            module.exports.insert(name);
        }
        Ok(())
    }

    /// An `if const` chain at module scope. The selected branch's items
    /// join the module; the others are parsed into a discarded module, so
    /// they must be well formed but are never resolved or checked.
    fn const_items(&mut self, module: &mut Module, declared: &mut HashSet<String>) -> Result<()> {
        let mut first = true;
        let mut taken = false;
        loop {
            let (holds, else_arm) = self.parser.const_arm(first)?;
            first = false;
            self.parser.expect(":")?;
            self.parser.kind(Kind::Newline, "a newline after `:`")?;
            self.parser.kind(Kind::Indent, "an indented block")?;
            let selected = holds && !taken;
            taken |= selected;
            let mut discarded = Module {
                name: module.name.clone(),
                ..Module::default()
            };
            let mut discarded_names = HashSet::default();
            while !matches!(self.parser.peek().kind, Kind::Dedent | Kind::Eof) {
                if self.parser.eat("pass") {
                    self.parser.kind(Kind::Newline, "the end of `pass`")?;
                } else if selected {
                    self.item(module, declared)?;
                } else {
                    let start = self.parser.block_imports.len();
                    self.item(&mut discarded, &mut discarded_names)?;
                    self.parser.block_imports.truncate(start);
                }
            }
            self.parser
                .kind(Kind::Dedent, "the end of an indented block")?;
            self.parser
                .fill(self.lexer, self.lookahead)
                .map_err(self.located)?;
            if else_arm || !(self.parser.peek().is("elif") || self.parser.peek().is("else")) {
                return Ok(());
            }
        }
    }
}

impl Module {
    fn names(&self) -> impl Iterator<Item = &String> {
        self.functions
            .iter()
            .map(|f| &f.name)
            .chain(self.declarations.iter().map(|a| &a.name))
            .chain(self.enums.iter().map(|e| &e.name))
            .chain(self.classes.iter().map(|c| &c.name))
            .chain(self.protocols.iter().map(|p| &p.name))
    }

    /// What kind of declaration `name` is, and where it is declared.
    fn declaration(&self, name: &str) -> Option<(&'static str, &Token)> {
        let function = self.functions.iter().find(|f| f.name == name).map(|f| {
            let kind = if self.constants.contains(name) {
                "constant"
            } else {
                "function"
            };
            (kind, &f.at)
        });
        function
            .or_else(|| {
                let a = self.declarations.iter().find(|a| a.name == name)?;
                Some((if a.dimension { "dimension" } else { "type" }, &a.at))
            })
            .or_else(|| {
                let e = self.enums.iter().find(|e| e.name == name)?;
                Some(("enum", &e.at))
            })
            .or_else(|| {
                let c = self.classes.iter().find(|c| c.name == name)?;
                Some(("class", &c.at))
            })
            .or_else(|| {
                let p = self.protocols.iter().find(|p| p.name == name)?;
                Some(("protocol", &p.at))
            })
    }
}

#[cfg_attr(feature = "profile", hotpath::measure)]
pub(super) fn single(source: &str) -> Result<Resolved> {
    let (module, at) = parse(source, None, String::new())?;
    // Only the standard library is reachable without a source root.
    if let Some(import) = module
        .imports
        .iter()
        .find(|import| import.module.split('.').next() != Some("std"))
    {
        return Err(import.at.error(format!(
            "cannot import `{}` without a source root; source-only compilation can import only `std` modules, so compile a file to import project modules",
            import.module
        )));
    }
    let mut loader = Loader {
        packages: vec![],
        active: vec![],
        loaded: HashMap::default(),
        prefetched: HashMap::default(),
        modules: vec![],
        dependencies: vec![],
        owners: vec![],
        appendix: None,
        inputs: vec![],
        script: false,
        namespaces: Default::default(),
    };
    loader.prefetch_from(&module.imports, 0, true);
    let entry = loader.standard_imports(&module)?;
    loader.modules.push(module);
    loader.dependencies.push(entry);
    loader.owners.push(0);
    scoped::resolve(loader, at, true, false, true)
}

pub(super) fn generated_interface(source: &str) -> Result<Resolved> {
    let (module, at) = parse(source, Some(Path::new("generated.plentyi")), String::new())?;
    if !module.imports.is_empty() {
        return Err(at.error("generated runtime interfaces must be self-contained"));
    }
    resolve(
        vec![module],
        vec![vec![]],
        at,
        Resolution::normal(false),
        &|_, _| None,
    )
}

#[cfg_attr(feature = "profile", hotpath::measure)]
pub(super) fn load(path: &Path, root: Option<&Path>, require_main: bool) -> Result<Resolved> {
    let (entry, graph) = file_graph(path, root)?;
    load_graph(&entry, &graph, require_main)
}

/// The canonical entry and the one-package graph that [`load`] compiles.
pub(super) fn file_graph(
    path: &Path,
    root: Option<&Path>,
) -> Result<(PathBuf, crate::project::SourceGraph)> {
    let entry = path
        .canonicalize()
        .map_err(|e| format!("reading {}: {e}", path.display()))?;
    let root = root
        .unwrap_or_else(|| entry.parent().unwrap())
        .canonicalize()
        .map_err(|e| format!("source root: {e}"))?;
    let graph = crate::project::SourceGraph {
        packages: vec![crate::project::SourcePackage {
            identity: String::new(),
            source_identity: String::new(),
            provenance: None,
            test_of: None,
            directory: None,
            root,
            library: None,
            dependencies: vec![],
        }],
    };
    Ok((entry, graph))
}

/// The canonical entry and packages [`load_graph`] would use: what names a
/// build of them in the program cache. `None` when loading would fail.
pub(crate) fn identity(path: &Path, graph: &crate::project::SourceGraph) -> Option<String> {
    let entry = path.canonicalize().ok()?;
    let packages = prepare_packages(graph).ok()?;
    Some(format!("{entry:?}\n{packages:?}"))
}

/// A file's path below its source root as a dotted module path, if every
/// component is an identifier and the file has a supported source or interface extension.
fn module_path_of(relative: &Path) -> Option<String> {
    if !crate::source_path::is_module(relative) {
        return None;
    }
    let names = relative
        .with_extension("")
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names
        .iter()
        .all(|name| is_module_name(name))
        .then(|| names.join("."))
}

/// Whether `name` can be one component of a module path.
fn is_module_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The namespace directory, source file or interface that `name` names at
/// the top of `root`, if any. `namespace` decides whether a directory is one.
fn local_module(
    root: &Path,
    name: &str,
    namespace: impl Fn(&Path) -> Namespace,
) -> Option<PathBuf> {
    Some(root.join(name))
        .filter(|path| namespace(path) != Namespace::Absent)
        .or_else(|| {
            crate::source_path::EXTENSIONS
                .iter()
                .map(|extension| root.join(name).with_extension(extension))
                .find(|path| path.exists())
        })
}

/// Whether a directory is a module namespace; see [`namespace`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Namespace {
    Absent,
    Modules,
    /// This directory, at or below the one classified, could not be read,
    /// so the classified directory may hold modules.
    Unreadable(PathBuf),
}

/// Whether `directory`, below the canonical `root`, is a module namespace:
/// some module path through it names a file, because it or one of its
/// subdirectories with a module-name component holds a supported source or
/// interface file whose stem is a module name. Other directories, such as a
/// Rust module or assets beside `a.plenty`, are not namespaces, so they
/// neither make `a` ambiguous nor collide with a name.
///
/// A link counts only when its canonical target is inside `root`, as for
/// imports, so files outside the project never decide resolution and the walk
/// never leaves the root. Each link target directory is visited once, so a
/// link cycle terminates; without links the directories form a tree. The walk
/// stops at the first module file. A directory that cannot be read keeps the
/// conflict rather than guessing that it holds no modules.
fn namespace(root: &Path, directory: &Path) -> Namespace {
    let Ok(start) = directory.canonicalize() else {
        return Namespace::Absent;
    };
    if !start.starts_with(root) || !start.is_dir() {
        return Namespace::Absent;
    }
    let mut targets = HashSet::<PathBuf>::default();
    targets.insert(start.clone());
    let mut pending = vec![start];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return Namespace::Unreadable(directory);
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return Namespace::Unreadable(directory);
            };
            let name = entry.file_name();
            let name = Path::new(&name);
            let module = crate::source_path::is_module(name);
            let stem = if module {
                name.file_stem()
            } else {
                Some(name.as_os_str())
            };
            if !stem.and_then(|s| s.to_str()).is_some_and(is_module_name) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                return Namespace::Unreadable(entry.path());
            };
            let (path, is_file, is_dir) = if kind.is_symlink() {
                // A dangling link or one leaving the root names nothing an
                // import could load.
                match entry.path().canonicalize() {
                    Ok(target) if target.starts_with(root) => {
                        let (file, dir) = (target.is_file(), target.is_dir());
                        (target, file, dir)
                    }
                    _ => continue,
                }
            } else {
                (entry.path(), kind.is_file(), kind.is_dir())
            };
            if module && is_file {
                return Namespace::Modules;
            }
            if !module && is_dir && (!kind.is_symlink() || targets.insert(path.clone())) {
                pending.push(path);
            }
        }
    }
    Namespace::Absent
}

/// Cap parallel module parsing at four threads: larger worker counts add
/// per-thread mimalloc heap RSS and cross-heap AST locality overhead without
/// improving wave wall time (issue #1114).
const MAX_PARSE_WORKERS: usize = 4;

struct ParsedModule {
    module: Module,
    at: Token,
    input: Option<inputs::File>,
    standard_inputs: Vec<inputs::File>,
}

type PrefetchedResult = std::result::Result<ParsedModule, Box<dyn Error + Send + Sync>>;

fn prefetch_key(source: &ModuleSource, owner: usize) -> (ModuleSource, usize) {
    match source {
        ModuleSource::Standard(_) => (source.clone(), 0),
        ModuleSource::File(_) => (source.clone(), owner),
    }
}

fn parse_source(source: &ModuleSource, text: &str, name: String) -> Result<(Module, Token)> {
    let (mut module, at) = parse_module(
        text,
        Some(&source.path()),
        name,
        matches!(source, ModuleSource::Standard("std.actor.blocking")),
    )?;
    if let ModuleSource::Standard(name) = source {
        module.actor_blocking_consumer = *name == "std.actor";
        module.facility_exports = facility_exports(name);
        if *name == "std.actor.http.server" {
            module.http_worker_consumer = at.file;
        }
    }
    Ok((module, at))
}

fn parse_imported(source: &ModuleSource, package: usize, name: String) -> PrefetchedResult {
    let (text, input, standard_inputs) = match source {
        ModuleSource::File(path) => {
            let text = source.read().map_err(sendable)?;
            let input = inputs::File::new(path, package, text.as_bytes());
            (text, Some(input), Vec::new())
        }
        ModuleSource::Standard(std_name) => {
            let (text, files) = read_standard_with_files(std_name).map_err(sendable)?;
            let std_inputs = files
                .into_iter()
                .map(|(relative, data)| inputs::File::standard(Path::new(relative), &data))
                .collect();
            (std::borrow::Cow::Owned(text), None, std_inputs)
        }
    };
    if let ModuleSource::File(path) = source {
        let header = crate::script::header(&text, &path.display().to_string()).map_err(sendable)?;
        if header.manifest.is_some() {
            return Err(sendable(
                format!(
                    "{}: imported modules cannot carry script manifests",
                    path.display()
                )
                .into(),
            ));
        }
    }
    let (module, at) = parse_source(source, &text, name).map_err(sendable)?;
    Ok(ParsedModule {
        module,
        at,
        input,
        standard_inputs,
    })
}

pub(super) struct Loader {
    packages: Vec<crate::project::SourcePackage>,
    active: Vec<ModuleSource>,
    loaded: HashMap<ModuleSource, usize>,
    /// Modules parsed ahead of the serial DFS walk, one import level at a time.
    /// DFS still consumes them in source order, so module order, inputs, cycle
    /// checks, and diagnostics are identical for any worker count.
    prefetched: HashMap<(ModuleSource, usize), PrefetchedResult>,
    modules: Vec<Module>,
    dependencies: Vec<Vec<usize>>,
    /// The package of each module, to resolve its imports again on an error
    /// path.
    owners: Vec<usize>,
    /// Taken by the first file read, which is the entry.
    appendix: Option<String>,
    /// Each source file read, with its imports' resolutions.
    inputs: Vec<inputs::File>,
    /// Only the selected entry may carry an embedded script manifest.
    script: bool,
    /// Each directory already classified by [`namespace`], so a large
    /// non-Plenty directory is walked once per build however many files
    /// import its same-named module.
    namespaces: std::cell::RefCell<HashMap<PathBuf, Namespace>>,
}
impl Loader {
    fn module_identity(&self, dependency: &ModuleSource, owner: usize) -> String {
        match dependency {
            ModuleSource::Standard(name) => (*name).into(),
            ModuleSource::File(path) => {
                let package = &self.packages[owner];
                let relative = module_path_of(path.strip_prefix(&package.root).unwrap()).unwrap();
                // `::` cannot occur in a source module path, so
                // dependency modules never share a key with entry
                // package modules.
                if owner == 0 {
                    relative
                } else {
                    format!("{}::{relative}", package.identity)
                }
            }
        }
    }

    fn collect_wave(
        &self,
        imports: &[Import],
        package: usize,
        standard_importer: bool,
        seen: &mut HashSet<(ModuleSource, usize)>,
        budget: &mut usize,
        wave: &mut Vec<(ModuleSource, usize, String)>,
    ) {
        for import in imports {
            if *budget == 0 {
                break;
            }
            let Ok((dependency, owner)) = self.import_path(import, package, standard_importer)
            else {
                // Stop scanning this module's imports so DFS reaches the same
                // resolution error without doing wasted work past it.
                break;
            };
            if self.loaded.contains_key(&dependency) || self.active.contains(&dependency) {
                continue;
            }
            let key = prefetch_key(&dependency, owner);
            if self.prefetched.contains_key(&key) || !seen.insert(key) {
                continue;
            }
            let identity = self.module_identity(&dependency, owner);
            *budget -= 1;
            wave.push((dependency, owner, identity));
        }
    }

    /// Reads and parses reachable imported modules in breadth-first waves on
    /// worker threads so the subsequent DFS walk consumes pre-parsed ASTs in
    /// exact source order.
    fn prefetch_from(&mut self, imports: &[Import], package: usize, standard_importer: bool) {
        if super::ide::active() || imports.is_empty() {
            return;
        }
        let workers = crate::parallel::workers().min(MAX_PARSE_WORKERS);
        if workers <= 1 {
            return;
        }
        let mut budget = 4096usize
            .saturating_sub(self.modules.len() + self.active.len() + self.prefetched.len());
        let max_waves = 128usize.saturating_sub(self.active.len());
        let mut seen = HashSet::default();
        let mut wave = Vec::new();
        self.collect_wave(
            imports,
            package,
            standard_importer,
            &mut seen,
            &mut budget,
            &mut wave,
        );
        let mut depth = 0usize;
        while !wave.is_empty() && depth < max_waves {
            depth += 1;
            let parsed = if wave.len() == 1 {
                let (ref source, owner, ref identity) = wave[0];
                vec![parse_imported(source, owner, identity.clone())]
            } else {
                // Schedule known-large modules first so a long parse does not
                // start at the tail of a wave; results are still consumed in
                // exact wave order below.
                let mut order: Vec<usize> = (0..wave.len()).collect();
                order.sort_by(|&a, &b| wave[b].0.known_len().cmp(&wave[a].0.known_len()));
                let dispatched = crate::parallel::map(order.len(), workers, |slot| {
                    let i = order[slot];
                    let (ref source, owner, ref identity) = wave[i];
                    (i, parse_imported(source, owner, identity.clone()))
                });
                let mut ordered: Vec<Option<PrefetchedResult>> =
                    (0..wave.len()).map(|_| None).collect();
                for (i, result) in dispatched {
                    ordered[i] = Some(result);
                }
                ordered.into_iter().map(Option::unwrap).collect()
            };
            let mut next_wave = Vec::new();
            for ((source, owner, _), result) in wave.into_iter().zip(parsed) {
                if depth < max_waves
                    && let Ok(ref parsed) = result
                {
                    self.collect_wave(
                        &parsed.module.imports,
                        owner,
                        matches!(source, ModuleSource::Standard(_)),
                        &mut seen,
                        &mut budget,
                        &mut next_wave,
                    );
                }
                self.prefetched.insert(prefetch_key(&source, owner), result);
            }
            wave = next_wave;
        }
    }
    /// Generated and in-memory modules have no package directory.
    fn standard_imports(&mut self, module: &Module) -> Result<Vec<usize>> {
        let mut deps = vec![];
        for import in &module.imports {
            let (dependency, _) = self.import_path(import, 0, true)?;
            let index = match self.loaded.get(&dependency) {
                Some(&index) => index,
                None => {
                    let ModuleSource::Standard(name) = dependency else {
                        return Err(import.at.error("expected a standard library import"));
                    };
                    self.file(dependency, 0, name.into())
                        .map_err(|e| import.at.error(e))?
                        .0
                }
            };
            deps.push(index);
        }
        Ok(deps)
    }

    fn namespace(&self, root: &Path, directory: &Path) -> Namespace {
        if let Some(known) = self.namespaces.borrow().get(directory) {
            return known.clone();
        }
        let found = namespace(root, directory);
        self.namespaces
            .borrow_mut()
            .insert(directory.to_path_buf(), found.clone());
        found
    }

    /// Reads the files named by `include_str` and `include_bytes` in the
    /// module, making each constant's initializer the literal it denotes.
    /// Each file on disk is a program input, so the program cache notices an
    /// edit; a standard module's files are part of the compiler.
    fn embed(&mut self, source: &ModuleSource, package: usize, module: &mut Module) -> Result<()> {
        for embed in std::mem::take(&mut module.embeds) {
            let data = match source {
                ModuleSource::File(path) => self.included(path, package, &embed)?,
                ModuleSource::Standard(name) => {
                    let (_, _, relative) = STANDARD_FILES
                        .iter()
                        .find(|(module, path, _)| module == name && *path == embed.path)
                        .ok_or_else(|| {
                            embed.at.error(format!(
                                "`{}` is not packaged with the standard library",
                                embed.path
                            ))
                        })?;
                    let file = crate::sysroot::stdlib_dir()
                        .map_err(|e| embed.at.error(e.to_string()))?
                        .join(relative);
                    let data = std::fs::read(&file).map_err(|e| {
                        embed.at.error(format!(
                            "reading standard library asset `{}`: {e}",
                            file.display()
                        ))
                    })?;
                    self.inputs
                        .push(inputs::File::standard(Path::new(relative), &data));
                    data
                }
            };
            let kind = if embed.text {
                Expression::Text(String::from_utf8(data).map_err(|e| {
                    embed.at.error(format!(
                        "`include_str` file `{}` is not valid UTF-8 at byte {}; use `include_bytes`",
                        embed.path,
                        e.utf8_error().valid_up_to()
                    ))
                })?)
            } else {
                Expression::Bytes(data)
            };
            module.functions[embed.function].body = vec![Stmt {
                at: embed.at.clone(),
                kind: Statement::Expr(Expr { at: embed.at, kind }),
            }];
        }
        Ok(())
    }

    /// The contents of the file that `embed` names in the module at `path`.
    fn included(&mut self, path: &Path, package: usize, embed: &Embed) -> Result<Vec<u8>> {
        let relative = Path::new(&embed.path);
        if relative.is_absolute() {
            return Err(embed.at.error(format!(
                "included path `{}` must be relative to the source file",
                embed.path
            )));
        }
        let joined = path.parent().unwrap_or(Path::new("")).join(relative);
        let file = included_file(&self.packages, package, &joined, &embed.path)
            .map_err(|message| embed.at.error(message))?;
        let data = std::fs::read(&file)
            .map_err(|e| embed.at.error(format!("reading `{}`: {e}", embed.path)))?;
        self.inputs
            .push(inputs::File::included(&joined, package, &data));
        Ok(data)
    }

    fn file(
        &mut self,
        source: ModuleSource,
        package: usize,
        name: String,
    ) -> Result<(usize, Token)> {
        if let Some(start) = self.active.iter().position(|p| p == &source) {
            let cycle = self.active[start..]
                .iter()
                .chain(std::iter::once(&source))
                .map(|p| p.path().display().to_string())
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(format!("circular import: {cycle}").into());
        }
        if self.active.len() >= 128 || self.modules.len() >= 4096 {
            return Err(
                "module graph exceeds the implementation limit (128 depth, 4096 modules)".into(),
            );
        }
        self.active.push(source.clone());
        let (mut module, at, input, from_prefetch) =
            if let Some(prefetched) = self.prefetched.remove(&prefetch_key(&source, package)) {
                let parsed = prefetched.map_err(|e| e as Box<dyn Error>)?;
                self.inputs.extend(parsed.standard_inputs);
                let input = parsed.input.map(|file| {
                    self.inputs.push(file);
                    self.inputs.len() - 1
                });
                (parsed.module, parsed.at, input, true)
            } else {
                let (mut text, input) = match &source {
                    ModuleSource::File(path) => {
                        let text = source.read()?;
                        self.inputs
                            .push(inputs::File::new(path, package, text.as_bytes()));
                        (text, Some(self.inputs.len() - 1))
                    }
                    ModuleSource::Standard(std_name) => {
                        let (text, files) = read_standard_with_files(std_name)?;
                        for (relative, data) in files {
                            self.inputs
                                .push(inputs::File::standard(Path::new(relative), &data));
                        }
                        (std::borrow::Cow::Owned(text), None)
                    }
                };
                if let ModuleSource::File(path) = &source {
                    let header = crate::script::header(&text, &path.display().to_string())?;
                    if header.manifest.is_some() {
                        let entry = self.active.len() == 1;
                        if !entry {
                            return Err(format!(
                                "{}: imported modules cannot carry script manifests",
                                path.display()
                            )
                            .into());
                        }
                        if !self.script && !super::ide::active() {
                            return Err(format!(
                                "{}: embedded manifest requires `plenty script`",
                                path.display()
                            )
                            .into());
                        }
                        if super::ide::active() {
                            crate::project::manifest::parse_script(
                                header.manifest.as_deref().unwrap(),
                                &path.display().to_string(),
                                path,
                            )?;
                        }
                        text = std::borrow::Cow::Owned(
                            header.source.expect("a manifest has masked source"),
                        );
                    }
                }
                if let Some(appendix) = self.appendix.take() {
                    text.to_mut().push_str(&appendix);
                }
                super::ide::loaded(
                    &source.path(),
                    matches!(source, ModuleSource::Standard(_)),
                    &text,
                );
                let (module, at) = parse_source(&source, &text, name)?;
                (module, at, input, false)
            };
        self.embed(&source, package, &mut module)?;
        let standard_importer = matches!(source, ModuleSource::Standard(_));
        if !from_prefetch {
            self.prefetch_from(&module.imports, package, standard_importer);
        }
        let mut deps = Vec::new();
        for import in &module.imports {
            let (dependency, owner) = self.import_path(import, package, standard_importer)?;
            if let Some(input) = input {
                self.inputs[input].import(&import.module, &dependency, owner);
            }
            // The implicit `std.fmt` import of an f-string has no source span.
            if super::ide::active() && !prelude_binding(&import.binding) {
                super::ide::module(
                    &import.module,
                    &dependency.path(),
                    matches!(dependency, ModuleSource::Standard(_)),
                    &import.at,
                );
            }
            let index = if let Some(index) = self.loaded.get(&dependency) {
                *index
            } else {
                // Canonical relative paths make alternate spellings refer to one module.
                let identity = self.module_identity(&dependency, owner);
                self.file(dependency, owner, identity)
                    .map_err(|e| import.at.error(e))?
                    .0
            };
            deps.push(index);
        }
        self.active.pop();
        if self.modules.len() >= 4096 {
            return Err(at.error("module graph exceeds the implementation limit of 4096 modules"));
        }
        let index = self.modules.len();
        self.loaded.insert(source, index);
        self.modules.push(module);
        self.dependencies.push(deps);
        self.owners.push(package);
        Ok((index, at))
    }

    /// Literal syntax can refer to the canonical class without binding a
    /// user-visible name. Load it after explicit imports to avoid cycles.
    fn decimal_literals(&mut self, entry: Option<&Module>) -> Result<()> {
        let source = ModuleSource::Standard("std.decimal");
        if !self.loaded.contains_key(&source)
            && self.modules.iter().chain(entry).any(|m| m.decimal_literals)
        {
            self.file(source, 0, "std.decimal".into())?;
        }
        Ok(())
    }

    fn merge_support(&mut self, entry: Option<&Module>) -> Result<()> {
        let source = ModuleSource::Standard("std.sync");
        if !self.loaded.contains_key(&source)
            && self.modules.iter().chain(entry).any(|m| m.parallel_merge)
        {
            self.file(source, 0, "std.sync".into())?;
        }
        Ok(())
    }

    /// Loads `std.bytes` for byte slices or stringlike byte methods when
    /// nothing has imported it. Byte-producing syntax includes literals,
    /// `include_bytes`, byte types and `as_bytes` method calls. An f-string
    /// field is not scanned: an f-string imports `std.fmt`, which imports
    /// `std.bytes`. `entry` is a module not yet in
    /// `self.modules`.
    fn slice_bytes(&mut self, entry: Option<&Module>) -> Result<()> {
        let source = ModuleSource::Standard("std.bytes");
        let modules = || self.modules.iter().chain(entry);
        if self.loaded.contains_key(&source)
            || !modules().any(|m| m.slices || m.byte_methods)
            || !modules().any(|m| m.mentions_bytes)
        {
            return Ok(());
        }
        self.file(source, 0, "std.bytes".into())?;
        Ok(())
    }

    fn import_path(
        &self,
        import: &Import,
        package: usize,
        standard_importer: bool,
    ) -> Result<(ModuleSource, usize)> {
        self.module_source(import, package, standard_importer)
            .map_err(|e| {
                self.module_import_error(import, package, standard_importer)
                    .unwrap_or(e)
            })
    }

    /// For `from p import sub` where `p.sub` is a module: `from` imports
    /// declarations only, since imports do not re-export (issue #587). Called
    /// only after an import fails, so ordinary imports probe nothing.
    fn module_import_error(
        &self,
        import: &Import,
        package: usize,
        standard_importer: bool,
    ) -> Option<Box<dyn Error>> {
        let item = import.item.as_ref()?;
        let module = Import {
            at: import.at.clone(),
            binding_at: import.binding_at.clone(),
            module: format!("{}.{item}", import.module),
            item: None,
            binding: String::new(),
        };
        self.module_source(&module, package, standard_importer)
            .ok()?;
        Some(
            import
                .at
                .error(from_module_message(&module.module, &import.binding)),
        )
    }

    fn module_source(
        &self,
        import: &Import,
        package: usize,
        standard_importer: bool,
    ) -> Result<(ModuleSource, usize)> {
        let first = import.module.split('.').next().unwrap();
        if first == "std" {
            let Some(module) = find_standard_module(&import.module) else {
                let available: Vec<_> = public_modules().collect();
                return Err(import.at.error(format!(
                    "unknown standard library module `{}`; available modules: {}",
                    import.module,
                    available.join(", ")
                )));
            };
            return Ok((ModuleSource::Standard(module.name), package));
        }
        if standard_importer {
            return Err(import.at.error(format!(
                "standard library modules can only import `std.*` modules, not `{}`",
                import.module
            )));
        }
        let parts: Vec<_> = import.module.split('.').collect();
        let Some(current) = self.packages.get(package) else {
            return Err(import.at.error(format!(
                "standard library modules can only import `std.*` modules, not `{}`",
                import.module
            )));
        };
        if let Some(&(_, owner)) = current
            .dependencies
            .iter()
            .find(|(alias, _)| alias == first)
        {
            let dependency = &self.packages[owner];
            if parts.len() == 1 {
                let library = dependency.library.clone().ok_or_else(|| {
                    import.at.error(format!(
                        "dependency `{first}` (package `{}`) has no library target",
                        dependency.display_name()
                    ))
                })?;
                return Ok((ModuleSource::File(library), owner));
            }
            return Ok((
                ModuleSource::File(self.local(&dependency.root, &parts[1..], import)?),
                owner,
            ));
        }
        Ok((
            ModuleSource::File(self.local(&current.root, &parts, import).map_err(|e| -> Box<dyn Error> {
                if self.packages.len() > 1 && local_module(&current.root, first, |path| {
                        self.namespace(&current.root, path)
                    })
                    .is_none() {
                    let mut e = Diagnostic::from_boxed(e);
                    e.message += &format!(
                        "\nnote: `{first}` is neither a local module nor a dependency declared by package `{}`",
                        if current.identity.is_empty() { "<entry>" } else { current.display_name() }
                    );
                    e
                } else {
                    e
                }
            })?),
            package,
        ))
    }

    /// Resolve `parts` below `root`, confined to that root.
    fn local(&self, root: &Path, parts: &[&str], import: &Import) -> Result<PathBuf> {
        let mut path = root.to_path_buf();
        for (i, part) in parts.iter().enumerate() {
            path.push(part);
            let files = crate::source_path::candidates(&path);
            let both = files.len() > 1;
            let namespace = if !both && !files.is_empty() {
                self.namespace(root, &path)
            } else {
                Namespace::Absent
            };
            if both || namespace != Namespace::Absent {
                let mut message = format!(
                    "ambiguous module `{}`: conflicting namespace or .plenty/.p/.plentyi/.pi files at {}: {}",
                    import.module,
                    path.display(),
                    files
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                if let Namespace::Unreadable(unreadable) = namespace {
                    message += &format!(
                        "\nnote: {} could not be read, so {} may hold Plenty modules",
                        unreadable.display(),
                        path.display()
                    );
                }
                return Err(import.at.error(message));
            }
            if i + 1 != parts.len() && !path.is_dir() {
                return Err(import.at.error(format!(
                    "module namespace {} is not a directory",
                    path.display()
                )));
            }
        }
        let file = crate::source_path::candidates(&path)
            .into_iter()
            .next()
            .unwrap_or_else(|| path.with_extension("plenty"));
        let canonical = file.canonicalize().map_err(|e| {
            import.at.error(format!(
                "loading `{}` at {}: {e}",
                import.module,
                file.display()
            ))
        })?;
        if !canonical.starts_with(root) {
            return Err(import.at.error("import resolves outside the source root"));
        }
        if module_path_of(canonical.strip_prefix(root).unwrap()).is_none() {
            return Err(import.at.error(
                "canonical imported paths must be .plenty/.p files or .plentyi/.pi interfaces with identifier components",
            ));
        }
        Ok(canonical)
    }
}

/// Load the program whose entry file belongs to `graph.packages[0]`.
///
/// Each package resolves imports against its own source root, `std`, and the
/// aliases of its direct dependencies only. Modules of packages other than the
/// entry package are qualified by the package identity, so equal module and
/// type names in unrelated packages stay distinct and an alias never becomes
/// part of a declaration's identity.
#[cfg_attr(feature = "profile", hotpath::measure)]
pub(super) fn load_graph(
    path: &Path,
    graph: &crate::project::SourceGraph,
    require_main: bool,
) -> Result<Resolved> {
    load_graph_with(path, graph, require_main, None, false)
}

/// [`load_graph`], with `appendix` added to the end of the entry file's text.
/// `plenty test` appends a generated `main`; the entry's own lines keep their
/// positions in diagnostics.
pub(super) fn load_graph_with(
    path: &Path,
    graph: &crate::project::SourceGraph,
    require_main: bool,
    appendix: Option<&str>,
    script: bool,
) -> Result<Resolved> {
    let (loader, at) = read_graph(path, graph, appendix, script)?;
    scoped::resolve(loader, at, require_main, false, true)
}

pub(super) fn read_graph(
    path: &Path,
    graph: &crate::project::SourceGraph,
    appendix: Option<&str>,
    script: bool,
) -> Result<(Loader, Token)> {
    let entry = path
        .canonicalize()
        .map_err(|e| format!("reading {}: {e}", path.display()))?;
    let packages = prepare_packages(graph)?;
    let root = &packages[0].root;
    if !entry.starts_with(root) {
        return Err(format!(
            "entry {} must be inside source root {}",
            entry.display(),
            root.display()
        )
        .into());
    }
    let mut loader = Loader {
        packages,
        active: vec![],
        loaded: HashMap::default(),
        prefetched: HashMap::default(),
        modules: vec![],
        dependencies: vec![],
        owners: vec![],
        appendix: appendix.map(str::to_owned),
        inputs: vec![],
        script,
        namespaces: Default::default(),
    };
    let (_, at) = loader.file(ModuleSource::File(entry), 0, String::new())?;
    Ok((loader, at))
}

struct Resolution {
    require_main: bool,
    local_uses: Option<Arc<scoped::CollectLocals>>,
}

impl Resolution {
    fn normal(require_main: bool) -> Self {
        Self {
            require_main,
            local_uses: None,
        }
    }
}

fn resolve_graph(mut loader: Loader, at: Token, options: Resolution) -> Result<Resolved> {
    loader.decimal_literals(None).map_err(|e| at.error(e))?;
    loader.merge_support(None).map_err(|e| at.error(e))?;
    loader.slice_bytes(None).map_err(|e| at.error(e))?;
    let inputs = inputs::Inputs::new(std::mem::take(&mut loader.inputs));
    let modules = std::mem::take(&mut loader.modules);
    let dependencies = std::mem::take(&mut loader.dependencies);
    let standard_indices: HashSet<usize> = loader
        .loaded
        .iter()
        .filter_map(|(source, &index)| matches!(source, ModuleSource::Standard(_)).then_some(index))
        .collect();
    let mut result = resolve(modules, dependencies, at, options, &|i, import| {
        loader.module_import_error(import, loader.owners[i], standard_indices.contains(&i))
    })?;
    result.inputs = inputs;
    result
        .standard_sources
        .extend(loader.loaded.keys().filter_map(|source| match source {
            ModuleSource::Standard(_) => Some(source.path().to_string_lossy().into_owned().into()),
            ModuleSource::File(_) => None,
        }));
    result.source_paths = loader
        .loaded
        .into_keys()
        .filter_map(|source| match source {
            ModuleSource::File(path) => Some(path),
            ModuleSource::Standard(_) => None,
        })
        .collect();
    result.source_paths.sort();
    result.source_root = loader.packages.first().map(|p| p.root.clone());
    Ok(result)
}

/// The canonical file at `joined` that `packages[package]` may include, or
/// why not; `spelled` is the path as the source wrote it. The program cache
/// and build reuse rerun this for each recorded include, so a hit never hides
/// one of these errors.
///
/// A package may include files below its package directory; a single file or
/// script, below its source root. Within that, a directory that holds a
/// `plenty.toml`, or is another package's directory or source root, belongs
/// to that package; the innermost one names the owner. A package and its
/// `-tests` package share their files.
pub(super) fn included_file(
    packages: &[crate::project::SourcePackage],
    package: usize,
    joined: &Path,
    spelled: &str,
) -> std::result::Result<PathBuf, String> {
    let file = joined
        .canonicalize()
        .map_err(|e| format!("reading `{spelled}`: {e}"))?;
    let includer = &packages[package];
    // Every path is canonical, so `..` and symbolic links are judged by where
    // the file really is. A package's source root is a real directory inside
    // its package directory (`prepare_packages`), so the directory bounds
    // both.
    let base = match &includer.directory {
        Some(directory) if file.starts_with(directory) => directory,
        Some(directory) => {
            return Err(format!(
                "included path `{spelled}` is outside the package directory {}",
                directory.display()
            ));
        }
        None if file.starts_with(&includer.root) => &includer.root,
        None => {
            return Err(format!(
                "included path `{spelled}` is outside the source root {}",
                includer.root.display()
            ));
        }
    };
    // A package and its explicitly owned tests share one package directory.
    // Merely copying an identity spelling grants no include exemption.
    let tests_of = |tests: &crate::project::SourcePackage, of: &crate::project::SourcePackage| {
        tests.test_of.as_deref() == Some(of.identity.as_str())
            && tests.directory.as_ref().is_some_and(|directory| {
                directory.join("tests").canonicalize().ok().as_ref() == Some(&tests.root)
            })
    };
    let sibling = |other: &crate::project::SourcePackage| {
        other.directory == includer.directory
            && (tests_of(other, includer) || tests_of(includer, other))
    };
    let owner = file
        .ancestors()
        .skip(1)
        .take_while(|directory| *directory != base.as_path())
        .find_map(|directory| {
            let other = packages.iter().enumerate().find(|&(index, other)| {
                index != package
                    && !sibling(other)
                    // A script owns no directory, not even its root.
                    && other.directory.is_some()
                    && (other.root == directory || other.directory.as_deref() == Some(directory))
            });
            match other {
                Some((_, other)) => Some(format!("package `{}`", other.display_name())),
                None => directory
                    .join(crate::project::manifest::MANIFEST)
                    .is_file()
                    .then(|| format!("the package in {}", directory.display())),
            }
        });
    match owner {
        Some(owner) => Err(format!(
            "included path `{spelled}` belongs to {owner}; {} may include only its own files",
            if includer.identity.is_empty() {
                "a file".to_string()
            } else {
                format!("package `{}`", includer.display_name())
            }
        )),
        None => Ok(file),
    }
}

/// `graph`'s packages with canonical roots and library paths, after the checks
/// every load makes: reserved and colliding names, and overlapping roots.
fn prepare_packages(
    graph: &crate::project::SourceGraph,
) -> Result<Vec<crate::project::SourcePackage>> {
    graph.validate()?;
    let mut packages = graph.packages.clone();
    for package in &mut packages {
        // A package's `src` (or `tests`) is judged where it is, not where a
        // link would send it: imports and includes are bounded by the
        // canonical root, so a linked root could expose any directory to a
        // dependency (issue #840). Single files and scripts own no package
        // directory and may be reached through linked directories. Collecting
        // the components drops a trailing `/` or `.`, through which `lstat`
        // would follow the link.
        if package.directory.is_some()
            && package
                .root
                .components()
                .collect::<PathBuf>()
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            return Err(format!(
                "source root {} is a symbolic link; a package's source root must be a directory",
                package.root.display()
            )
            .into());
        }
        package.root = package
            .root
            .canonicalize()
            .map_err(|e| format!("source root {}: {e}", package.root.display()))?;
        if let Some(directory) = &package.directory {
            package.directory = Some(
                directory
                    .canonicalize()
                    .map_err(|e| format!("package directory {}: {e}", directory.display()))?,
            );
        }
        let root = &package.root;
        if !root.is_dir() {
            return Err(format!("source root {} is not a directory", root.display()).into());
        }
        if let Some(directory) = &package.directory
            && !root.starts_with(directory)
        {
            return Err(format!(
                "source root {} must be inside the package directory {}",
                root.display(),
                directory.display()
            )
            .into());
        }
        if namespace(root, &root.join("std")) != Namespace::Absent
            || ["std.plenty", "std.p", "std.plentyi", "std.pi"]
                .iter()
                .any(|name| root.join(name).exists())
        {
            return Err(format!(
                "`std` is reserved for the toolchain standard library; rename the local module or namespace in {}",
                root.display()
            )
            .into());
        }
        for (alias, _) in &package.dependencies {
            if alias == "std" {
                return Err("`std` is reserved for the toolchain standard library and cannot name a dependency".into());
            }
            if let Some(local) = local_module(root, alias, |path| namespace(root, path)) {
                return Err(format!(
                    "dependency `{alias}` collides with the local module {}; rename the module or the dependency",
                    local.display()
                )
                .into());
            }
        }
        if let Some(library) = &mut package.library {
            *library = library
                .canonicalize()
                .map_err(|e| format!("library {}: {e}", library.display()))?;
            if library
                .strip_prefix(root)
                .ok()
                .and_then(module_path_of)
                .is_none()
            {
                return Err(format!(
                    "library {} must be a .plenty/.p module with identifier components inside {}",
                    library.display(),
                    root.display()
                )
                .into());
            }
        }
    }
    for (i, a) in packages.iter().enumerate() {
        for b in &packages[i + 1..] {
            if a.root.starts_with(&b.root) || b.root.starts_with(&a.root) {
                return Err(format!(
                    "package source roots {} and {} overlap",
                    a.root.display(),
                    b.root.display()
                )
                .into());
            }
        }
    }
    Ok(packages)
}

/// Local names in scope and where each was bound. The positions serve
/// editor queries; see `ide`.
type Locals = HashMap<String, Pos>;

/// Bind `names` at the statement or case `at`, after which each name is written.
fn bind(locals: &mut Locals, names: &[String], at: &Token) {
    let pos = Pos::of(at);
    for name in names {
        super::ide::bind_local(at, pos, name, false, Find::After(name.clone()));
        locals.insert(name.clone(), pos);
    }
}

type Usage = Arc<std::sync::atomic::AtomicBool>;

struct BlockImport {
    binding: String,
    target: ImportTarget,
    used: Usage,
}

enum ImportTarget {
    Symbol(String),
    Module(Arc<ModuleBinding>),
}

struct ModuleBinding {
    import: Import,
    exports: Arc<HashMap<String, String>>,
    // Private members also prevent a nested module from taking their name.
    members: Option<Arc<HashSet<String>>>,
}

#[derive(Clone)]
struct Scope {
    block_imports: Arc<Vec<BlockImport>>,
    aliases: Arc<HashMap<String, (Pos, TypeRef)>>,
    captures: HashSet<String>,
    uncaptured: HashSet<String>,
    local_uses: Option<Arc<scoped::CollectLocals>>,
    module: String,
    // Module-wide tables are shared: every function, class, and closure gets
    // its own scope, and copying these per scope is quadratic (issue #53).
    /// Names the module declares. Each resolves to its qualified name, which
    /// is built on use: storing it would double this table (issue #57).
    declared: Arc<HashSet<String>>,
    /// Names bound by `from module import name`, and their symbols.
    imported: Arc<HashMap<String, String>>,
    /// Prelude names that std modules declare, and their symbols. Any binding
    /// the source makes hides one.
    prelude: Arc<HashMap<String, String>>,
    /// Binding usage is shared by parallel resolution and nested scopes.
    import_uses: Arc<HashMap<String, Usage>>,
    namespaces: Arc<HashMap<String, Arc<ModuleBinding>>>,
    constants: Arc<HashMap<String, String>>,
    /// Type parameters in scope: a declaration has few, so a scan beats
    /// building a hash set per function (issue #436).
    type_params: Vec<String>,
    associated_parameters: Vec<String>,
    associated_members: Arc<HashMap<String, HashSet<String>>>,
    projection_bounds: Vec<(String, String)>,
    dimension_bindings: dimension_diagnostics::Bindings,
    dimension_shadows: Arc<std::sync::Mutex<dimension_diagnostics::Shadows>>,
}

/// Rejects references to a function's parameters or captures inside its leading
/// static assertions before name resolution can bind them to module constants.
fn reject_assertion_bindings(
    e: &Expr,
    inputs: &[(String, TypeRef)],
    captures: &[Capture],
    scope: &Scope,
) -> Result<()> {
    let is_binding = |name: &str| {
        !scope.type_param(name)
            && (inputs.iter().any(|(n, _)| n == name) || captures.iter().any(|c| c.name == name))
    };
    match &e.kind {
        Expression::Name(name) if is_binding(name) => Err(e.at.error(format!(
            "static assertions cannot use parameter `{name}`; use only constants and value parameters"
        ))),
        Expression::Group(inner)
        | Expression::Unary(_, inner)
        | Expression::Try(inner)
        | Expression::NamedArgument(_, inner)
        | Expression::Member(inner, _, _) => {
            reject_assertion_bindings(inner, inputs, captures, scope)
        }
        Expression::Binary(_, a, b) | Expression::Index(a, b) => {
            reject_assertion_bindings(a, inputs, captures, scope)?;
            reject_assertion_bindings(b, inputs, captures, scope)
        }
        Expression::Conditional { condition, yes, no } => {
            reject_assertion_bindings(condition, inputs, captures, scope)?;
            reject_assertion_bindings(yes, inputs, captures, scope)?;
            reject_assertion_bindings(no, inputs, captures, scope)
        }
        Expression::Call(name, args) => {
            if is_binding(name) {
                return Err(e.at.error(format!(
                    "static assertions cannot use parameter `{name}`; use only constants and value parameters"
                )));
            }
            for arg in args {
                reject_assertion_bindings(arg, inputs, captures, scope)?;
            }
            Ok(())
        }
        Expression::Method(base, _, args, _)
        | Expression::GenericMethod(base, _, _, args, _)
        | Expression::Invoke(base, args) => {
            reject_assertion_bindings(base, inputs, captures, scope)?;
            for arg in args {
                reject_assertion_bindings(arg, inputs, captures, scope)?;
            }
            Ok(())
        }
        Expression::Tuple(items)
        | Expression::Constructor(_, items)
        | Expression::GenericCall(_, _, items) => {
            for item in items {
                reject_assertion_bindings(item, inputs, captures, scope)?;
            }
            Ok(())
        }
        Expression::GenericValue(name, _) if is_binding(name) => Err(e.at.error(format!(
            "static assertions cannot use parameter `{name}`; use only constants and value parameters"
        ))),
        Expression::Slice(base, bounds) => {
            reject_assertion_bindings(base, inputs, captures, scope)?;
            for bound in bounds.iter() {
                reject_assertion_bindings(bound, inputs, captures, scope)?;
            }
            Ok(())
        }
        Expression::Collection { entries, .. } => {
            for (k, v) in entries {
                reject_assertion_bindings(k, inputs, captures, scope)?;
                if let Some(v) = v {
                    reject_assertion_bindings(v, inputs, captures, scope)?;
                }
            }
            Ok(())
        }
        Expression::Format(format) => {
            for arg in format.operands() {
                reject_assertion_bindings(arg, inputs, captures, scope)?;
            }
            Ok(())
        }
        Expression::Ambiguous { generic, index } => {
            reject_assertion_bindings(generic, inputs, captures, scope)?;
            if let Ok(index) = index {
                reject_assertion_bindings(index, inputs, captures, scope)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

impl Scope {
    fn dimension_shadow(&self, at: &Token) {
        if self.type_params.is_empty() || self.dimension_bindings.is_empty() {
            return;
        }
        let hidden: Vec<_> = self
            .dimension_bindings
            .iter()
            .filter(|(name, _)| self.type_param(name.split('.').next().unwrap()))
            .map(|(name, _)| name.clone())
            .collect();
        if !hidden.is_empty() {
            self.dimension_shadows
                .lock()
                .unwrap()
                .entry((at.file, at.line))
                .or_default()
                .extend(hidden);
        }
    }
    fn type_param(&self, name: &str) -> bool {
        self.type_params.iter().any(|p| p == name)
    }
    fn fresh_capture_binding<'a>(
        &self,
        names: impl IntoIterator<Item = &'a String>,
        at: &Token,
    ) -> Result<()> {
        if let Some(name) = names.into_iter().find(|name| self.captures.contains(*name)) {
            return Err(at.error(format!(
                "cannot shadow closure capture `{name}` with a new binding"
            )));
        }
        Ok(())
    }
    fn use_import(&self, binding: &str) {
        if let Some(used) = self.import_uses.get(binding) {
            used.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    fn symbol(&self, path: &str, at: &Token) -> Result<Option<String>> {
        if self.declared.contains(path) {
            return Ok(Some(qualified(&self.module, path)));
        }
        if let Some(symbol) = self.imported.get(path) {
            self.use_import(path);
            return Ok(Some(symbol.clone()));
        }
        if let Some(symbol) = self.prelude.get(path)
            && !self.namespace_root(path)
        {
            return Ok(Some(symbol.clone()));
        }
        if let Some((prefix, member)) = path.rsplit_once('.')
            && let Some(namespace) = self.namespaces.get(prefix)
        {
            let exports = &namespace.exports;
            self.use_import(prefix);
            return exports.get(member).cloned().map(Some).ok_or_else(|| {
                let bytes = exports.get("Bytes").is_some_and(|s| s == "std.bytes.Bytes");
                at.error(
                    self.module_path(path)
                        .or_else(|| bytes.then(|| removed_export("std.bytes", member)).flatten())
                        .unwrap_or_else(|| {
                            format!("`{path}` is private or is not a declared export")
                        }),
                )
            });
        }
        Ok(None)
    }
    /// The diagnostic for a use of `path` when it is a bound module path or
    /// encloses one: a module is not a value (issue #587).
    fn module_path(&self, path: &str) -> Option<String> {
        let example = |module: &str| {
            self.namespaces[module]
                .exports
                .keys()
                .min()
                .map(|name| format!(", such as `{module}.{name}`"))
                .unwrap_or_default()
        };
        if self.namespaces.contains_key(path) {
            return Some(format!(
                "`{path}` is a module, not a declaration; name one of its declarations{}",
                example(path)
            ));
        }
        let module = self
            .namespaces
            .keys()
            .filter(|module| nested_member(path, module).is_some())
            .min()?;
        Some(format!(
            "`{path}` is a module namespace, not a declaration; name a declaration of an imported module{}",
            example(module)
        ))
    }
    fn namespace_root(&self, name: &str) -> bool {
        self.namespaces
            .keys()
            .any(|p| p.split('.').next() == Some(name))
    }
    fn ty(&self, ty: &mut TypeRef) -> Result<()> {
        let mut left = crate::op::MAX_IDENTITY_NAME_LEN;
        self.resolve_ty(ty, 1, &mut left)
    }
    fn resolve_ty(&self, ty: &mut TypeRef, depth: usize, left: &mut usize) -> Result<()> {
        self.dimension_shadow(&ty.at);
        if ty.concrete.is_some() || ty.value_expression().is_some() {
            return Ok(());
        }
        if let Some(name) = &ty.name
            && let Some((pos, target)) = self.aliases.get(name)
        {
            if !ty.args.is_empty() {
                return Err(ty.at.error("a type alias cannot take type arguments"));
            }
            ide::refer_local(&ty.at, *pos, name);
            // Bound expansion before cloning. A tiny chain of pair aliases can
            // otherwise double the syntax tree at every declaration, before
            // concrete type checking has a chance to enforce its own limits.
            fn charge(t: &TypeRef, depth: usize, left: &mut usize) -> Result<()> {
                if depth > 64 {
                    return Err(t
                        .at
                        .error("type nesting exceeds the implementation limit of 64"));
                }
                *left = left.checked_sub(1).ok_or_else(|| {
                    t.at.error("local type alias expansion exceeds the implementation limit")
                })?;
                for arg in &t.args {
                    charge(arg, depth + 1, left)?;
                }
                Ok(())
            }
            charge(target, depth, left)?;
            let at = ty.at.clone();
            *ty = target.clone();
            ty.at = at;
            return Ok(());
        }
        if let Some(name) = &ty.name
            && matches!(name.as_str(), "Pow" | "Root")
            && !self.type_param(name)
            && self.symbol(name, &ty.at)?.is_none()
        {
            // Dimension operators are fallback names. In particular, the
            // existing std.fs.Root type keeps its ordinary imported meaning.
            ty.name = Some(format!("${name}"));
        }
        for (i, arg) in ty.args.iter_mut().enumerate() {
            if i != 1 || !matches!(ty.name.as_deref(), Some("$Pow" | "$Root")) {
                self.resolve_ty(arg, depth + 1, left)?;
            }
        }
        let associated_binding = ty.associated_binding().is_some();
        if let Some(name) = &mut ty.name {
            let projection = name
                .split_once('.')
                .filter(|(parameter, _)| self.type_param(parameter))
                .map(|(parameter, member)| {
                    let protocol = self
                        .projection_bounds
                        .iter()
                        .find_map(|(n, protocol)| (n == parameter).then_some(protocol));
                    (parameter, member, protocol)
                });
            if let Some((_, member, Some(protocol))) = projection
                && self.associated_members[protocol].contains(member)
            {
                if !ty.args.is_empty() {
                    return Err(ty
                        .at
                        .error("an associated type projection cannot take type arguments"));
                }
                ty.metadata.get_or_insert_with(Default::default).projection = true;
                return Ok(());
            }
            if self.type_param(name) {
                if self.associated_parameters.contains(name) {
                    ty.metadata
                        .get_or_insert_with(Default::default)
                        .associated_type = true;
                }
                return Ok(());
            }
            // Imports can bind a builtin spelling only to that same identity.
            // Avoid probing the module table for these common types (issue #57).
            if builtin(name) || dimensions::syntax(name) {
                if self.imported.contains_key(name) {
                    self.use_import(name);
                }
                return Ok(());
            }
            let symbol = match (self.symbol(name, &ty.at), projection) {
                (Ok(None), Some((parameter, member, protocol))) => {
                    let message = if let Some(protocol) = protocol {
                        format!("protocol `{protocol}` has no associated type `{member}`")
                    } else {
                        format!(
                            "type parameter `{parameter}` has no protocol bound with associated types"
                        )
                    };
                    return Err(ty.at.error(message));
                }
                (result, _) => result?,
            };
            if let Some(symbol) = symbol {
                // The implicit `self` type is anchored at the `def` keyword,
                // where no type name is written.
                if super::ide::active() && ty.at.text() == name.split('.').next() {
                    let written = name.chars().count() as u32;
                    super::ide::refer(&ty.at, Find::At(written), super::ide::global(&symbol));
                }
                if let Some(getter) = self.constants.get(&symbol) {
                    if associated_binding {
                        return Err(ty.at.error(
                            "an associated type equality requires a type, found a constant",
                        ));
                    }
                    if !ty.args.is_empty() {
                        return Err(ty.at.error(format!(
                            "module constant `{name}` cannot take arguments; use its bare name as a value argument"
                        )));
                    }
                    *ty = TypeRef::value(Expr {
                        at: ty.at.clone(),
                        kind: Expression::Call(getter.clone(), vec![]),
                    });
                    return Ok(());
                }
                *name = symbol;
            } else if !matches!(
                name.as_str(),
                "&" | "&mut" | "|" | VIEW_TYPE | MUT_VIEW_TYPE
            ) {
                return Err(ty.at.error(super::unknown_type(name)));
            }
        }
        Ok(())
    }
    /// Resolves a class's bounds, assertions, fields, and methods, in that order.
    fn class(&self, c: &mut classes::ClassDecl) -> Result<()> {
        let mut scope = self.clone();
        scope
            .type_params
            .extend(c.type_params.iter().map(|(n, _)| n.clone()));
        for bound in c.type_params.iter_mut().filter_map(|(_, b)| b.as_mut()) {
            scope.ty(bound)?;
        }
        for assertion in &mut c.asserts {
            scope.expr(&mut assertion.condition, &Locals::default())?;
            if let Some(message) = &mut assertion.message {
                scope.expr(message, &Locals::default())?;
            }
        }
        for (_, t) in &mut c.fields {
            scope.ty(t)?;
        }
        for f in &mut c.methods {
            scope.function(f)?;
        }
        Ok(())
    }
    fn function(&self, f: &mut Function) -> Result<()> {
        let mut scope = self.clone();
        scope.captures = f.captures.iter().map(|c| c.name.clone()).collect();
        scope
            .type_params
            .extend(f.type_params.iter().map(|(n, _)| n.clone()));
        // A bound may refer to a projection on a later parameter. Resolve
        // the protocol name for each parameter before visiting any bound's RHS.
        if !scope.associated_members.is_empty() && !f.type_params.is_empty() {
            for (parameter, bound) in &f.type_params {
                scope.projection_bounds.retain(|(n, _)| n != parameter);
                let Some(bound) = bound else { continue };
                let Some(name) = &bound.name else { continue };
                if scope.type_param(name) || builtin(name) {
                    continue;
                }
                let protocol = scope.symbol(name, &bound.at)?.or_else(|| {
                    // Editor recovery can revisit an already qualified bound.
                    scope
                        .associated_members
                        .contains_key(name)
                        .then(|| name.clone())
                });
                if let Some(protocol) =
                    protocol.filter(|p| scope.associated_members.contains_key(p))
                {
                    scope.projection_bounds.push((parameter.clone(), protocol));
                }
            }
        }
        for (_, bound) in &mut f.type_params {
            if let Some(bound) = bound {
                scope.ty(bound)?;
            }
        }
        for (_, ty) in &mut f.inputs {
            scope.ty(ty)?;
            dimensions::validate_input(ty, &scope.type_params)?;
        }
        scope.ty(&mut f.output)?;
        for default in f.defaults.iter_mut().flatten() {
            scope.expr(default, &Locals::default())?;
        }
        for assertion in &mut f.asserts {
            reject_assertion_bindings(&assertion.condition, &f.inputs, &f.captures, &scope)?;
            scope.expr(&mut assertion.condition, &Locals::default())?;
            if let Some(message) = &mut assertion.message {
                reject_assertion_bindings(message, &f.inputs, &f.captures, &scope)?;
                scope.expr(message, &Locals::default())?;
            }
        }
        let mut locals = Locals::default();
        for (name, ty) in &f.inputs {
            let pos = Pos::of(&ty.at);
            super::ide::bind_local(&f.at, pos, name, true, Find::Before(name.clone()));
            locals.insert(name.clone(), pos);
        }
        for capture in &f.captures {
            let pos = Pos::of(&f.at);
            super::ide::bind_local(
                &f.at,
                pos,
                &capture.name,
                false,
                Find::After(capture.name.clone()),
            );
            locals.insert(capture.name.clone(), pos);
        }
        scope.block(&mut f.body, &mut locals)
    }
    fn block(&self, body: &mut [Stmt], locals: &mut Locals) -> Result<()> {
        // A block without declarations borrows the enclosing tables. On the first
        // declaration, fork just this block and share the untouched tables.
        let mut scope = std::borrow::Cow::Borrowed(self);
        for stmt in body {
            scope.dimension_shadow(&stmt.at);
            match &mut stmt.kind {
                Statement::Import(range) => {
                    let scope = scope.to_mut();
                    for index in range.clone() {
                        let import = &scope.block_imports[index];
                        let binding = &import.binding;
                        let root = binding.split('.').next().unwrap();
                        if locals.contains_key(root)
                            || scope.type_param(root)
                            || scope.aliases.contains_key(root)
                            || scope.imported.contains_key(root)
                            || scope.namespaces.contains_key(binding)
                            || (matches!(import.target, ImportTarget::Symbol(_))
                                && scope.namespace_root(root))
                        {
                            return Err(stmt.at.error(format!(
                                "import binding `{binding}` conflicts with an existing name"
                            )));
                        }
                        match &import.target {
                            ImportTarget::Symbol(symbol) => {
                                Arc::make_mut(&mut scope.imported)
                                    .insert(binding.clone(), symbol.clone());
                            }
                            ImportTarget::Module(namespace) => {
                                bind_namespace(&mut scope.namespaces, namespace.clone())?;
                            }
                        }
                        Arc::make_mut(&mut scope.import_uses)
                            .insert(binding.clone(), import.used.clone());
                    }
                }
                Statement::Alias(name, target) => {
                    if builtin(name)
                        || name == "std"
                        || scope.type_param(name)
                        || scope.declared.contains(name)
                        || scope.imported.contains_key(name)
                        || scope.namespace_root(name)
                        || scope.aliases.contains_key(name)
                    {
                        return Err(stmt.at.error(format!(
                            "type alias `{name}` conflicts with an existing name"
                        )));
                    }
                    scope.ty(target)?;
                    let pos = Pos::of(&stmt.at);
                    if ide::active() {
                        ide::declare(
                            ide::local_key(&stmt.at, pos, name),
                            ide::SymbolKind::Local,
                            name,
                            &stmt.at,
                            Find::After(name.clone()),
                            ide::Shape::Line,
                            "",
                        );
                    }
                    Arc::make_mut(&mut scope.to_mut().aliases)
                        .insert(name.clone(), (pos, (**target).clone()));
                }
                Statement::With {
                    manager,
                    name,
                    body,
                } => {
                    scope.expr(manager, locals)?;
                    scope.fresh_capture_binding(name.iter(), &stmt.at)?;
                    let mut inner = locals.clone();
                    bind(&mut inner, name.as_slice(), &stmt.at);
                    scope.block(body, &mut inner)?;
                }
                Statement::Expr(e) | Statement::Yield(e) => scope.expr(e, locals)?,
                Statement::Return(e) => {
                    if let Some(e) = e {
                        scope.expr(e, locals)?;
                    }
                }
                Statement::Assign {
                    name,
                    annotation,
                    value,
                    mutable,
                } => {
                    if scope.captures.contains(name) && (*mutable || annotation.is_some()) {
                        return Err(stmt.at.error("cannot redeclare a closure capture"));
                    }
                    if let Some(ty) = annotation {
                        scope.ty(ty)?;
                    }
                    scope.expr(value, locals)?;
                    match locals.get(name) {
                        Some(&pos) => super::ide::refer(
                            &stmt.at,
                            Find::After(name.clone()),
                            super::ide::local_key(&stmt.at, pos, name),
                        ),
                        None => bind(locals, std::slice::from_ref(name), &stmt.at),
                    }
                }
                Statement::Unpack { names, value, .. } => {
                    scope.fresh_capture_binding(names.iter(), &stmt.at)?;
                    scope.expr(value, locals)?;
                    bind(locals, names, &stmt.at);
                }
                Statement::Augment { target, value, .. } => {
                    scope.expr(target, locals)?;
                    scope.expr(value, locals)?;
                }
                Statement::SetIndex { target, value } => match &mut ungroup_mut(target).kind {
                    Expression::Tuple(targets) => {
                        scope.expr(value, locals)?;
                        let mut pending = targets.iter_mut().collect::<Vec<_>>();
                        pending.reverse();
                        while let Some(target) = pending.pop() {
                            let target = ungroup_mut(target);
                            if matches!(target.kind, Expression::Tuple(_)) {
                                let Expression::Tuple(children) = &mut target.kind else {
                                    unreachable!()
                                };
                                pending.extend(children.iter_mut().rev());
                                continue;
                            }
                            // A name target binds as unpacking does, so it must
                            // not resolve to a declaration of the same name.
                            if let Expression::Name(name) = &target.kind {
                                scope.fresh_capture_binding([name], &target.at)?;
                                match locals.get(name) {
                                    Some(&pos) => super::ide::refer_local(&target.at, pos, name),
                                    None => bind(locals, std::slice::from_ref(name), &target.at),
                                }
                            } else {
                                scope.expr(target, locals)?;
                            }
                        }
                    }
                    _ => {
                        scope.expr(target, locals)?;
                        scope.expr(value, locals)?;
                    }
                },
                Statement::If {
                    condition,
                    yes,
                    elifs,
                    no,
                } => {
                    scope.expr(condition, locals)?;
                    scope.block(yes, &mut locals.clone())?;
                    for elif in elifs {
                        scope.expr(&mut elif.condition, locals)?;
                        scope.block(&mut elif.body, &mut locals.clone())?;
                    }
                    scope.block(no, &mut locals.clone())?;
                }
                Statement::While { condition, body } => {
                    scope.expr(condition, locals)?;
                    scope.block(body, &mut locals.clone())?;
                }
                Statement::For {
                    name,
                    iterable,
                    body,
                } => {
                    scope.expr(iterable, locals)?;
                    scope.fresh_capture_binding(name.iter(), &stmt.at)?;
                    let mut inner = locals.clone();
                    bind(&mut inner, name, &stmt.at);
                    scope.block(body, &mut inner)?;
                }
                Statement::Match { value, cases } => {
                    scope.match_block(value, cases, &stmt.at, locals)?
                }
                Statement::MutableTarget(_)
                | Statement::Pass
                | Statement::Break
                | Statement::Continue => {}
            }
        }
        Ok(())
    }
    fn match_block(
        &self,
        value: &mut Expr,
        cases: &mut [enums::Case],
        at: &Token,
        locals: &Locals,
    ) -> Result<()> {
        self.expr(value, locals)?;
        for case in cases {
            let mut inner = locals.clone();
            case.pattern.qualifiers_mut(true, &mut |ty| self.ty(ty))?;
            let bindings = case.pattern.bindings();
            self.fresh_capture_binding(bindings.iter().copied(), at)?;
            let bindings: Vec<String> = bindings.into_iter().cloned().collect();
            bind(&mut inner, &bindings, &case.at);
            self.block(&mut case.body, &mut inner)?;
        }
        Ok(())
    }
    fn expr(&self, e: &mut Expr, locals: &Locals) -> Result<()> {
        self.dimension_shadow(&e.at);
        fn root(e: &Expr) -> Option<&str> {
            match &e.kind {
                Expression::Name(n)
                | Expression::Call(n, _)
                | Expression::GenericCall(n, _, _)
                | Expression::GenericValue(n, _) => n.split('.').next(),
                Expression::Member(base, _, _)
                | Expression::Method(base, _, _, _)
                | Expression::GenericMethod(base, _, _, _, _) => root(base),
                _ => None,
            }
        }
        /// The name an index expression starts from.
        fn leading(e: &Expr) -> Option<&str> {
            match &e.kind {
                Expression::Index(base, _)
                | Expression::Slice(base, _)
                | Expression::Group(base)
                | Expression::Unary(_, base) => leading(base),
                Expression::Ambiguous { index, .. } => index.as_ref().ok().and_then(|i| leading(i)),
                _ => root(e),
            }
        }
        if matches!(e.kind, Expression::Ambiguous { .. }) {
            let Expression::Ambiguous { generic, index } =
                std::mem::replace(&mut e.kind, Expression::Unit)
            else {
                unreachable!()
            };
            let local = |name: &str| locals.contains_key(name.split('.').next().unwrap());
            let indexes = match &generic.kind {
                // Whether `name` is a field or a generic method depends on the
                // receiver's type, which is not known here. Nothing but a local
                // can be an index, so the bracket contents decide. A receiver
                // path that does not start at a local names a declaration.
                Expression::GenericMethod(base, ..) => {
                    path(base).is_none_or(|p| local(&p))
                        && index.as_ref().is_ok_and(|index| matches!(&index.kind, Expression::Index(_, i) if leading(i).is_some_and(local)))
                }
                // A module constant is a value, so brackets on it index it
                // (issue #562). Constants are never generic.
                Expression::GenericValue(name, _) => {
                    root(&generic).is_some_and(local)
                        || (!self.type_param(name)
                            && self
                                .symbol(name, &generic.at)
                                .ok()
                                .flatten()
                                .is_some_and(|symbol| self.constants.contains_key(&symbol)))
                }
                _ => root(&generic).is_some_and(local),
            };
            e.kind = if indexes {
                let index =
                    index.map_err(|diagnostic| -> Box<dyn std::error::Error> { diagnostic })?;
                match generic.kind {
                    Expression::GenericCall(_, _, args)
                    | Expression::GenericMethod(_, _, _, args, _) => {
                        Expression::Invoke(index, args)
                    }
                    _ => index.kind,
                }
            } else {
                generic.kind
            };
        }
        if let Some(name) =
            root(e).filter(|n| !locals.contains_key(*n) && self.uncaptured.contains(*n))
        {
            return Err(e.at.error(format!(
                "anonymous functions cannot capture `{name}`; pass it as a parameter"
            )));
        }
        if let Expression::Name(name) | Expression::Call(name, _) = &e.kind
            && self.type_param(name)
            && locals.contains_key(name)
        {
            return Err(e
                .at
                .error("a type parameter name cannot also name a value binding"));
        }
        // Brackets on a local always index it. These had no index reading.
        if let Expression::GenericCall(name, types, _) | Expression::GenericValue(name, types) =
            &e.kind
        {
            let base = name.split('.').next().unwrap();
            if locals.contains_key(base) {
                return Err(match types.as_slice() {
                    [_, extra, ..] => extra.at.error("indexing takes one expression"),
                    _ => types.first().map_or(&e.at, |t| &t.at).error(format!(
                        "`{base}` is a local binding, so these brackets index it; expected an index expression, not a type"
                    )),
                });
            }
        }
        fn path(e: &Expr) -> Option<String> {
            match &e.kind {
                Expression::Name(n) => Some(n.clone()),
                Expression::Member(base, n, _) => Some(format!("{}.{n}", path(base)?)),
                _ => None,
            }
        }
        let candidate = match &e.kind {
            Expression::Method(base, name, _, _) => path(base).map(|p| format!("{p}.{name}")),
            Expression::GenericMethod(base, name, _, _, _) => {
                path(base).map(|p| format!("{p}.{name}"))
            }
            Expression::Member(..) => path(e),
            _ => None,
        };
        let candidate = candidate.filter(|p| !locals.contains_key(p.split('.').next().unwrap()));
        let symbol = match &candidate {
            Some(candidate) => self.symbol(candidate, &e.at)?,
            None => None,
        };
        // An unresolved path, such as `p.sub` bound only by `import p.sub`,
        // is a module path when it is or encloses a bound one.
        if symbol.is_none()
            && let Expression::Member(..) = e.kind
            && let Some(message) = candidate.as_deref().and_then(|p| self.module_path(p))
        {
            return Err(e.at.error(message));
        }
        if let Some(symbol) = symbol {
            let member = match &e.kind {
                Expression::Member(_, name, MemberSite::Ordinary(pos))
                | Expression::Method(_, name, _, pos) => Some((name.as_str(), *pos)),
                Expression::GenericMethod(_, name, _, _, pos) => Some((&**name, *pos)),
                _ => None,
            };
            if let Some((name, pos)) = member.filter(|_| super::ide::active()) {
                let target = self.constants.get(&symbol).unwrap_or(&symbol);
                super::ide::refer_member(&e.at, pos, name, super::ide::global(target));
            }
            if let Some(getter) = self.constants.get(&symbol) {
                if !matches!(e.kind, Expression::Member(..)) {
                    return Err(e.at.error("a module constant is a value, not a callable"));
                }
                e.kind = Expression::Call(getter.clone(), vec![]);
                return Ok(());
            }
            e.kind = match &mut e.kind {
                Expression::Method(_, _, args, _) => Expression::Call(symbol, std::mem::take(args)),
                Expression::GenericMethod(_, _, types, args, _) => {
                    Expression::GenericCall(symbol, std::mem::take(types), std::mem::take(args))
                }
                _ => Expression::Name(symbol),
            };
            // The resolved name must not pass through local resolution a second time.
            if let Expression::GenericCall(_, types, _) = &mut e.kind {
                for ty in types {
                    self.ty(ty)?;
                }
            }
            if let Expression::Call(_, args) | Expression::GenericCall(_, _, args) = &mut e.kind {
                for arg in args {
                    self.expr(arg, locals)?;
                }
            }
            canonical_facility_expression(e);
            return Ok(());
        }
        if let Expression::Name(name) | Expression::Call(name, _) = &e.kind
            && !locals.contains_key(name)
            && let Some((pos, target)) = self.aliases.get(name)
        {
            ide::refer_local(&e.at, *pos, name);
            let mut ty = Box::new(target.clone());
            ty.at = e.at.clone();
            e.kind = if let Expression::Call(_, args) = &mut e.kind {
                for arg in args.iter_mut() {
                    self.expr(arg, locals)?;
                }
                Expression::Constructor(ty, std::mem::take(args))
            } else {
                Expression::Type(ty)
            };
            return Ok(());
        }
        let builtin_call = matches!(&e.kind, Expression::Call(name, _) | Expression::GenericCall(name, _, _) if SHADOWABLE_BUILTINS.contains(&name.as_str()));
        // Allocator selection rewrites function values and direct
        // calls before lowering. Retain the binding decision made here.
        if let Some(uses) = &self.local_uses
            && let Expression::Name(name) | Expression::Call(name, _) = &e.kind
            && locals.contains_key(name)
        {
            uses.record(e);
        }
        let scoped_call = matches!(e.kind, Expression::Call(..));
        match &mut e.kind {
            Expression::Name(n)
            | Expression::Call(n, _)
            | Expression::GenericCall(n, _, _)
            | Expression::GenericValue(n, _)
                if !locals.contains_key(n) && !self.type_param(n) =>
            {
                let written = n.chars().count() as u32;
                if let Some(symbol) = self.symbol(n, &e.at)? {
                    *n = symbol;
                } else if builtin_call {
                    // Bind the builtin in this module, before lowering sees
                    // other modules' declarations in the combined program.
                    *n = format!("{BUILTIN_CALL}{n}");
                } else if !builtin(n) {
                    // `p` alone, bound by `import p` or `import p.sub`.
                    if let Some(message) = self.module_path(n) {
                        return Err(e.at.error(message));
                    }
                    let module = self.module.as_str();
                    let module = if scoped_call
                        && self
                            .local_uses
                            .as_ref()
                            .is_some_and(|uses| uses.bind_primitive(n))
                    {
                        super::scoped_alloc::PRIMITIVES
                    } else {
                        module
                    };
                    *n = qualified(module, n);
                }
                if super::ide::active() {
                    let target = self.constants.get(n).unwrap_or(n);
                    super::ide::refer(&e.at, Find::At(written), super::ide::global(target));
                }
            }
            Expression::Name(n)
            | Expression::Call(n, _)
            | Expression::GenericCall(n, _, _)
            | Expression::GenericValue(n, _)
                if super::ide::active() =>
            {
                if let Some(&pos) = locals.get(n) {
                    super::ide::refer_local(&e.at, pos, n);
                }
            }
            _ => {}
        }
        if let Expression::Name(n)
        | Expression::Call(n, _)
        | Expression::GenericCall(n, _, _)
        | Expression::GenericValue(n, _) = &e.kind
            && !locals.contains_key(n)
            && !self.type_param(n)
            && let Some(getter) = self.constants.get(n)
        {
            if !matches!(e.kind, Expression::Name(_)) {
                return Err(e.at.error("a module constant is a value, not a callable"));
            }
            e.kind = Expression::Call(getter.clone(), vec![]);
            return Ok(());
        }
        match &mut e.kind {
            Expression::GenericMethod(base, _, types, args, _) => {
                self.expr(base, locals)?;
                for ty in types {
                    self.ty(ty)?;
                }
                for arg in args {
                    self.expr(arg, locals)?;
                }
            }
            Expression::Anonymous(function) => {
                for capture in &function.captures {
                    if !locals.contains_key(&capture.name) {
                        return Err(e.at.error(format!(
                            "capture requires a local binding `{}`",
                            capture.name
                        )));
                    }
                }
                let mut scope = self.clone();
                scope.uncaptured.extend(locals.keys().cloned());
                scope.function(function)?;
            }
            Expression::GenericValue(_, types) => {
                for ty in types {
                    self.ty(ty)?;
                }
            }
            Expression::GenericCall(_, types, args) => {
                for ty in types {
                    self.ty(ty)?;
                }
                for arg in args {
                    self.expr(arg, locals)?;
                }
            }
            Expression::Call(_, args) | Expression::Tuple(args) => {
                for arg in args {
                    self.expr(arg, locals)?;
                }
            }
            Expression::Format(format) => {
                for arg in format.operands_mut() {
                    self.expr(arg, locals)?;
                }
            }
            Expression::Member(base, _, _)
            | Expression::NamedArgument(_, base)
            | Expression::Group(base)
            | Expression::Unary(_, base)
            | Expression::Try(base) => self.expr(base, locals)?,
            Expression::Method(base, _, args, _) | Expression::Invoke(base, args) => {
                self.expr(base, locals)?;
                for arg in args {
                    self.expr(arg, locals)?;
                }
            }
            Expression::Index(a, b) | Expression::Binary(_, a, b) => {
                self.expr(a, locals)?;
                self.expr(b, locals)?;
            }
            Expression::Slice(base, bounds) => {
                self.expr(base, locals)?;
                for bound in bounds.iter_mut() {
                    self.expr(bound, locals)?;
                }
            }
            Expression::Conditional { condition, yes, no } => {
                self.expr(condition, locals)?;
                self.expr(yes, locals)?;
                self.expr(no, locals)?;
            }
            Expression::Match(value, cases) => {
                let at = e.at.clone();
                self.match_block(value, cases, &at, locals)?
            }
            Expression::Checked(_, body) | Expression::Block(body) => {
                self.block(body, &mut locals.clone())?
            }

            Expression::Type(t) => self.ty(t)?,
            Expression::Constructor(t, args) => {
                self.ty(t)?;
                for arg in args {
                    self.expr(arg, locals)?;
                }
            }
            Expression::Collection {
                entries, clauses, ..
            } => {
                let mut inner = locals.clone();
                for clause in clauses {
                    match clause {
                        Clause::For(n, e) | Clause::Unpack(n, _, e) => {
                            self.fresh_capture_binding(n.iter(), &e.at)?;
                            self.expr(e, &inner)?;
                            for name in n.iter() {
                                let pos = Pos::of(&e.at);
                                super::ide::bind_local(
                                    &e.at,
                                    pos,
                                    name,
                                    false,
                                    Find::Before(name.clone()),
                                );
                                inner.insert(name.clone(), pos);
                            }
                        }
                        Clause::If(e) => self.expr(e, &inner)?,
                    }
                }
                for (a, b) in entries {
                    self.expr(a, &inner)?;
                    if let Some(b) = b {
                        self.expr(b, &inner)?;
                    }
                }
            }
            Expression::Ambiguous { .. } => unreachable!("resolved on entry"),
            Expression::ClassNew(..)
            | Expression::ClassReady(..)
            | Expression::Decimal(_)
            | Expression::Number(_)
            | Expression::Text(_)
            | Expression::Bytes(_)
            | Expression::Bool(_)
            | Expression::Unit
            | Expression::Name(_) => {}
        }
        canonical_facility_expression(e);
        Ok(())
    }
}

fn canonical_facility_expression(e: &mut Expr) {
    // The parser recognizes the unqualified `channel[T](...)` spelling before
    // imports are known. Give imported spellings the exact same AST afterwards.
    if let Expression::GenericCall(name, types, args) = &mut e.kind
        && name == "channel"
    {
        e.kind = Expression::Constructor(
            Box::new(TypeRef {
                at: e.at.clone(),
                concrete: None,
                metadata: None,
                name: Some(name.clone()),
                args: std::mem::take(types),
            }),
            std::mem::take(args),
        );
    }
    if let Expression::GenericValue(name, types) = &mut e.kind
        && matches!(
            name.as_str(),
            "SpawnError"
                | "AppendError"
                | "IndexError"
                | "DictInitError"
                | "SendError"
                | "SendTimeoutError"
                | "Selected"
                | "SubmitError"
                | "ParallelError"
                | "Sender"
                | "Receiver"
                | "Future"
        )
    {
        e.kind = Expression::Type(Box::new(TypeRef {
            at: e.at.clone(),
            concrete: None,
            metadata: None,
            name: Some(name.clone()),
            args: std::mem::take(types),
        }));
    }
}

/// Modules with fewer functions or classes resolve them on the calling
/// thread, which is faster than starting helpers for them.
const PARALLEL_FUNCTIONS: usize = 256;
const PARALLEL_CLASSES: usize = 64;

/// The errors a `checked:` block returns, and `NonZero[T]`, declared as
/// ordinary classes so construction, fields, printing and patterns follow the
/// class rules. Every compilation shares these unqualified declarations; see
/// book/src/design/language/03-types/numbers.md#checked-blocks and
/// book/src/design/language/03-types/numbers.md#nonzero-integers.
const ARITHMETIC_ERRORS_PATH: &str = "<builtin arithmetic errors>";
const ARITHMETIC_ERRORS: &str = "\
pub class ZeroDivisionError:
    pass

pub class OverflowError[T]:
    pub wrapped: T

pub class ShiftCountError[T]:
    pub count: T

@copy
pub class Quantity[T, D: Dimension]:
    value: T

    pub def get(self) -> T:
        self.value

    pub def to(self, unit: Quantity[T, D]) -> T:
        (self / unit).get()

@newtype
@copy
pub class NonZero[T: ZeroTest]:
    value: T

    pub def get(self) -> T:
        self.value

@newtype
@copy
pub class Positive[T: IntType]:
    value: T

    pub def get(self) -> T:
        self.value

@newtype
@copy
pub class NonNegative[T: IntType]:
    value: T

    pub def get(self) -> T:
        self.value

@copy
pub class Bounded[T: IntType, const lo: T, const hi: T]:
    value: T

    pub def get(self) -> T:
        self.value
";

/// The component after `outer` in `inner` when `outer` is a strict dotted
/// prefix of it: `other` for `p` in `p.other.x`.
fn nested_member<'a>(outer: &str, inner: &'a str) -> Option<&'a str> {
    inner
        .strip_prefix(outer)?
        .strip_prefix('.')?
        .split('.')
        .next()
}

/// The diagnostic for `from` naming the module `module`, which `binding`
/// would have bound.
fn from_module_message(module: &str, binding: &str) -> String {
    format!(
        "`from` imports declarations, and `{module}` is a module; use `import {module}` or `import {module} as {binding}`"
    )
}

/// The module binding of the implicit `std.order` import.
const ORDER_BINDING: &str = "__plenty_order";

/// Whether an import was added for a prelude name and has no source span.
fn prelude_binding(binding: &str) -> bool {
    binding == fstrings::FMT_BINDING || binding == ORDER_BINDING
}

/// Binds the prelude name `name` to the standard module's declaration in a
/// module that imports it implicitly as `binding`, unless the module declares
/// or imports its own `name` (issue #632).
fn prelude_name(
    name: &str,
    binding: &str,
    m: &Module,
    deps: &[usize],
    exports: &[Arc<HashMap<String, String>>],
    scope: &mut Scope,
) {
    if scope.declared.contains(name)
        || scope.imported.contains_key(name)
        || scope.namespace_root(name)
    {
        return;
    }
    let symbol = m
        .imports
        .iter()
        .zip(deps)
        .find(|(import, _)| import.binding == binding)
        .and_then(|(_, &dependency)| exports[dependency].get(name));
    if let Some(symbol) = symbol {
        Arc::make_mut(&mut scope.prelude).insert(name.into(), symbol.clone());
    }
}

/// Apply namespace collision rules only to imports visible together.
fn bind_namespace(
    namespaces: &mut Arc<HashMap<String, Arc<ModuleBinding>>>,
    new: Arc<ModuleBinding>,
) -> Result<()> {
    let import = &new.import;
    for prior in namespaces.values() {
        let other = &prior.import;
        let (outer, inner, module, member) =
            if let Some(member) = nested_member(&other.binding, &import.binding) {
                (other, import, prior, member)
            } else if let Some(member) = nested_member(&import.binding, &other.binding) {
                (import, other, &new, member)
            } else {
                continue;
            };
        let tail = inner.binding.rsplit('.').next().unwrap();
        let hint = format!(
            "bind the nested module under another name, such as `import {} as {tail}`",
            inner.module
        );
        // A binding path names its own module path; an alias
        // would make `p` and `p.other` unrelated modules.
        if outer.binding != outer.module {
            return Err(import.at.error(format!(
                "`{}` conflicts with `{}`: the alias `{}` cannot enclose a module path; {hint}",
                import_text(import),
                import_text(other),
                outer.binding,
            )));
        }
        if module
            .members
            .as_ref()
            .is_some_and(|members| members.contains(member))
        {
            return Err(import.at.error(format!(
                "`{}` conflicts with `{}`: module `{}` declares `{member}`, so `{}.{member}` would name both; {hint}",
                import_text(import),
                import_text(other),
                outer.module,
                outer.binding,
            )));
        }
    }
    Arc::make_mut(namespaces).insert(import.binding.clone(), new);
    Ok(())
}

fn import_text(import: &Import) -> String {
    let (text, default) = match &import.item {
        Some(item) => (format!("from {} import {item}", import.module), item),
        None => (format!("import {}", import.module), &import.module),
    };
    if *default == import.binding {
        text
    } else {
        format!("{text} as {}", import.binding)
    }
}

/// Why `import` cannot bind its name in module `m`, given the imports
/// `before` it, which are already bound in `scope`. `exported` is whether the
/// imported module exports the item, and `identical_builtin` whether that
/// export is the builtin of the same name, which may be imported (issue #801).
fn import_conflict(
    m: &Module,
    before: &[Import],
    import: &Import,
    scope: &Scope,
    exported: bool,
    identical_builtin: bool,
) -> Option<String> {
    let binding = &import.binding;
    let root = binding.split('.').next().unwrap();
    let alias = match &import.item {
        Some(item) => format!("`from {} import {item} as ...`", import.module),
        None => format!("`import {} as ...`", import.module),
    };
    let earlier = |other: &Import| {
        if other.module == import.module && other.item == import.item {
            format!(
                "`{}` repeats the import at line {}; remove the redundant import",
                import_text(import),
                other.at.line
            )
        } else {
            format!(
                "import binding `{binding}` conflicts with `{}` at line {}; bind one of them under another name, as in {alias}",
                import_text(other),
                other.at.line
            )
        }
    };
    if builtin(root) && !identical_builtin {
        return Some(if import.item.as_deref() == Some(root) && !exported {
            format!(
                "import binding `{binding}` conflicts with the builtin `{root}`: it is a prelude name, available without an import, and `{}` does not export it; remove the import",
                import.module
            )
        } else {
            format!(
                "import binding `{binding}` conflicts with the builtin `{root}`, a prelude name; bind the import under another name, as in {alias}"
            )
        });
    }
    if scope.declared.contains(root) {
        let (kind, at) = m.declaration(root)?;
        return Some(format!(
            "import binding `{binding}` conflicts with the {kind} `{root}` declared at line {}; rename the {kind} or bind the import under another name, as in {alias}",
            at.line
        ));
    }
    if scope.imported.contains_key(root) {
        let other = before
            .iter()
            .find(|o| o.item.is_some() && o.binding == root)?;
        return Some(earlier(other));
    }
    if scope.namespaces.contains_key(binding) {
        let other = before
            .iter()
            .find(|o| o.item.is_none() && o.binding == *binding)?;
        return Some(earlier(other));
    }
    if scope.namespace_root(root) && import.item.is_some() {
        let other = before
            .iter()
            .find(|o| o.item.is_none() && o.binding.split('.').next() == Some(root))?;
        return Some(format!(
            "import binding `{binding}` conflicts with the module namespace `{root}` bound by `{}` at line {}; bind the import under another name, as in {alias}",
            import_text(other),
            other.at.line
        ));
    }
    None
}

type SubmoduleError<'a> = dyn Fn(usize, &Import) -> Option<Box<dyn Error>> + 'a;

/// `submodule(i, import)` is the diagnostic for `from p import sub` in module
/// `i` when `p.sub` is a module, or `None`; it is called only on that error path.
#[cfg_attr(feature = "profile", hotpath::measure)]
fn resolve(
    mut modules: Vec<Module>,
    mut dependencies: Vec<Vec<usize>>,
    at: Token,
    options: Resolution,
    submodule: &SubmoduleError,
) -> Result<Resolved> {
    let (errors, _) = parse(
        ARITHMETIC_ERRORS,
        Some(Path::new(ARITHMETIC_ERRORS_PATH)),
        String::new(),
    )?;
    modules.push(errors);
    dependencies.push(vec![]);

    if let Some(embed) = modules.iter().flat_map(|m| &m.embeds).next() {
        return Err(embed.at.error(
            "`include_str` and `include_bytes` read a file relative to the source file, so they require compiling a file",
        ));
    }
    let constants: Arc<HashMap<String, String>> = Arc::new(
        modules
            .iter()
            .flat_map(|m| {
                m.constants.iter().map(|name| {
                    let symbol = qualified(&m.name, name);
                    (symbol.clone(), format!("$const.{symbol}"))
                })
            })
            .collect(),
    );
    let associated_members: Arc<HashMap<String, HashSet<String>>> = Arc::new(
        modules
            .iter()
            .flat_map(|m| {
                m.protocols
                    .iter()
                    .filter(|p| !p.associated.is_empty())
                    .map(|p| {
                        (
                            qualified(&m.name, &p.name),
                            p.associated
                                .iter()
                                .map(|member| member.name.clone())
                                .collect(),
                        )
                    })
            })
            .collect(),
    );
    let exports: Vec<Arc<HashMap<String, String>>> = modules
        .iter()
        .map(|m| {
            Arc::new(
                m.exports
                    .iter()
                    .map(|n| (n.clone(), qualified(&m.name, n)))
                    .chain(m.facility_exports.iter().map(|n| {
                        let name = n.rsplit('.').next().unwrap_or(n);
                        (name.to_string(), n.to_string())
                    }))
                    .collect(),
            )
        })
        .collect();
    // `import p` and `import p.other` coexist unless module `p` has a member
    // `other`, which `p.other` would also name (issue #568). Collect member
    // names only for modules bound by such an enclosing import. Dependencies
    // precede their importers and are qualified when resolved, so names are
    // read before that.
    let mut members: HashMap<usize, Arc<HashSet<String>>> = HashMap::default();
    for (m, deps) in modules.iter().zip(&dependencies) {
        let namespaces = || {
            m.imports
                .iter()
                .zip(deps)
                .filter(|(import, _)| import.item.is_none())
        };
        for (outer, &d) in namespaces() {
            if outer.binding == outer.module
                && !members.contains_key(&d)
                && namespaces()
                    .any(|(inner, _)| nested_member(&outer.binding, &inner.binding).is_some())
            {
                let module = &modules[d];
                let names = module
                    .names()
                    .chain(&module.constants)
                    .chain(exports[d].keys())
                    .cloned()
                    .collect();
                members.insert(d, Arc::new(names));
            }
        }
    }
    // Capture visible alias spellings before module resolution qualifies names.
    // Order by the declaration/import in the using module, then declaration
    // order within a namespace import. Never depend on hash iteration order.
    let derived: Vec<Vec<_>> = modules
        .iter()
        .map(|m| {
            m.declarations
                .iter()
                .filter(|a| a.dimension && a.target.concrete.is_none())
                .map(|a| (a.name.clone(), qualified(&m.name, &a.name)))
                .collect()
        })
        .collect();
    let mut dimension_names = dimension_diagnostics::Names::default();
    let bindings: Vec<Arc<Vec<_>>> = modules
        .iter()
        .zip(&dependencies)
        .map(|(m, deps)| {
            let mut visible = Vec::new();
            for a in &m.declarations {
                if a.dimension && a.target.concrete.is_none() {
                    visible.push((a.at.line, 0, a.name.clone(), qualified(&m.name, &a.name)));
                }
            }
            for (import, &dependency) in m
                .imports
                .iter()
                .take(m.imports.len() - m.block_import_count)
                .zip(deps)
            {
                for (order, (name, symbol)) in derived[dependency].iter().enumerate() {
                    if exports[dependency].get(name) != Some(symbol) {
                        continue;
                    }
                    let spelling = match &import.item {
                        Some(item) if item == name => import.binding.clone(),
                        Some(_) => continue,
                        None => format!("{}.{name}", import.binding),
                    };
                    visible.push((import.at.line, order, spelling, symbol.clone()));
                }
            }
            visible.sort_by_key(|(line, order, _, _)| (*line, *order));
            let bindings: Arc<Vec<_>> =
                Arc::new(visible.into_iter().map(|(_, _, n, s)| (n, s)).collect());
            if let Some(at) = m
                .declarations
                .first()
                .map(|a| &a.at)
                .or_else(|| m.imports.first().map(|i| &i.at))
            {
                // Empty bindings (including builtin modules with no file) must
                // not overwrite a source-string module's diagnostic scope.
                if !bindings.is_empty() {
                    dimension_names
                        .bindings
                        .insert(at.file, Arc::clone(&bindings));
                }
            }
            bindings
        })
        .collect();
    let dimension_shadows = Arc::new(std::sync::Mutex::new(
        dimension_diagnostics::Shadows::default(),
    ));
    let mut result = Resolved {
        warnings: Vec::new(),
        // Like `std`, the arithmetic errors' constructors are emitted only
        // when a program uses them.
        standard_sources: HashSet::from_iter([ARITHMETIC_ERRORS_PATH.into()]),

        source_paths: vec![],
        source_root: None,
        protocols: vec![],
        functions: vec![],
        declarations: vec![],
        enums: vec![],
        classes: vec![],
        access: AccessMap::default(),
        public_api: vec![],
        dimension_names,
        at,
        require_main: options.require_main,
        inputs: inputs::Inputs::default(),
    };
    for (i, deps) in dependencies.iter().enumerate() {
        // Dependencies precede their importers, so each import's module is
        // in `earlier`, already resolved.
        let (earlier, rest) = modules.split_at_mut(i);
        let m = &mut rest[0];
        let module_count = m.imports.len() - m.block_import_count;
        let mut scope = Scope {
            block_imports: Arc::default(),
            aliases: Arc::default(),
            captures: HashSet::default(),
            uncaptured: HashSet::default(),
            local_uses: options.local_uses.clone(),
            type_params: Vec::new(),
            associated_parameters: Vec::new(),
            associated_members: Arc::clone(&associated_members),
            projection_bounds: Vec::new(),
            module: m.name.clone(),
            declared: Arc::new(m.names().cloned().collect()),
            imported: Arc::default(),
            prelude: Arc::default(),
            import_uses: Arc::new(
                m.imports
                    .iter()
                    .take(module_count)
                    .map(|i| (i.binding.clone(), Usage::default()))
                    .collect(),
            ),
            namespaces: Arc::default(),
            constants: constants.clone(),
            dimension_bindings: Arc::clone(&bindings[i]),
            dimension_shadows: Arc::clone(&dimension_shadows),
        };
        if m.http_worker_consumer.is_some() {
            // Imports from the compiled-in actor module only. No constructor,
            // type or worker operation is added to an application's namespace.
            result.access.http_worker_consumer = m.http_worker_consumer;
        }
        let mut block_imports = Vec::with_capacity(m.block_import_count);
        for (index, (import, dependency)) in m.imports.iter().zip(deps).enumerate() {
            let root = import.binding.split('.').next().unwrap();
            let export = import
                .item
                .as_ref()
                .and_then(|item| exports[*dependency].get(item));
            let identical_builtin = export.is_some_and(|symbol| symbol == root);
            let local = index >= module_count;
            if (builtin(root) && !identical_builtin)
                || scope.declared.contains(root)
                || scope.imported.contains_key(root)
                || scope.namespaces.contains_key(&import.binding)
                || (scope.namespace_root(root) && import.item.is_some())
            {
                let message = import_conflict(
                    m,
                    &m.imports[..index],
                    import,
                    &scope,
                    export.is_some(),
                    identical_builtin,
                )
                .unwrap_or_else(|| {
                    format!(
                        "import binding `{}` conflicts with an existing name",
                        import.binding
                    )
                });
                return Err(import.binding_at.error(message));
            }
            if let Some(item) = &import.item {
                let name = exports[*dependency].get(item).ok_or_else(|| {
                    // The module's declarations, already resolved, are in `result`.
                    let declared = earlier.get(*dependency).is_some_and(|d| {
                        let symbol = qualified(&d.name, item);
                        constants.contains_key(&symbol)
                            || result.functions.iter().any(|f| f.name == symbol)
                            || result.declarations.iter().any(|a| a.name == symbol)
                            || result.enums.iter().any(|e| e.name == symbol)
                            || result.classes.iter().any(|c| c.name == symbol)
                            || result.protocols.iter().any(|p| p.name == symbol)
                    });
                    (!declared)
                        .then(|| submodule(i, import))
                        .flatten()
                        .or_else(|| {
                            removed_export(&import.module, item).map(|m| import.at.error(m))
                        })
                        .unwrap_or_else(|| {
                            import.at.error(format!(
                                "`{}.{item}` is private or is not a declared export",
                                import.module
                            ))
                        })
                })?;
                if super::ide::active() {
                    let symbol = constants.get(name).unwrap_or(name);
                    super::ide::refer(
                        &import.at,
                        super::ide::Find::Imported(item.clone()),
                        super::ide::global(symbol),
                    );
                }
                if local {
                    block_imports.push(BlockImport {
                        binding: import.binding.clone(),
                        target: ImportTarget::Symbol(name.clone()),
                        used: Usage::default(),
                    });
                } else {
                    Arc::make_mut(&mut scope.imported).insert(import.binding.clone(), name.clone());
                }
            } else {
                let mut visible = exports[*dependency].clone();
                if m.actor_blocking_consumer && import.module == "std.actor.blocking" {
                    for helper in [
                        "actor_attach",
                        "actor_detach",
                        "actor_clear",
                        "actor_notice",
                        "actor_home_epoch",
                        "actor_mail",
                        "actor_has_mail",
                        "actor_retire",
                        "actor_submit",
                        "actor_submit_native",
                        "actor_take",
                        "actor_abandon",
                        "actor_job_pool",
                    ] {
                        Arc::make_mut(&mut visible)
                            .insert(helper.into(), qualified("std.actor.blocking", helper));
                    }
                }
                if m.http_worker_consumer.is_some() && import.module == "std.actor" {
                    for helper in ["HttpWorkers", "http_workers", "http_retry"] {
                        Arc::make_mut(&mut visible)
                            .insert(helper.into(), qualified("std.actor", helper));
                    }
                }
                let namespace = Arc::new(ModuleBinding {
                    import: import.clone(),
                    exports: visible,
                    members: members.get(dependency).cloned(),
                });
                if local {
                    block_imports.push(BlockImport {
                        binding: import.binding.clone(),
                        target: ImportTarget::Module(namespace),
                        used: Usage::default(),
                    });
                } else {
                    bind_namespace(&mut scope.namespaces, namespace)?;
                }
            }
        }
        scope.block_imports = Arc::new(block_imports);
        for (name, binding) in [
            ("FormatError", fstrings::FMT_BINDING),
            ("Order", ORDER_BINDING),
        ] {
            prelude_name(name, binding, m, deps, &exports, &mut scope);
        }
        // Derive after imports are resolved so constructor eligibility uses
        // expanded semantic aliases, including unit and Result error aliases.
        if !m.serial.is_empty() {
            let mut aliases: HashMap<String, TypeRef> = result
                .declarations
                .iter()
                .map(|a| (a.name.clone(), a.target.clone()))
                .collect();
            for alias in &m.declarations {
                let mut target = alias.target.clone();
                scope.ty(&mut target)?;
                aliases.insert(qualified(&m.name, &alias.name), target);
            }
            if super::ide::active() {
                for name in &m.serial {
                    super::ide::serial(qualified(&m.name, name));
                }
                let classes = m
                    .classes
                    .iter()
                    .flat_map(|c| c.wire_names.iter().map(|(i, _)| (&c.name, &c.fields[*i].0)));
                let enums = m.enums.iter().flat_map(|e| {
                    e.wire_names
                        .iter()
                        .map(|(i, _)| (&e.name, &e.variants[*i].0))
                });
                for (owner, member) in classes.chain(enums) {
                    super::ide::wire_named(format!("{}.{member}", qualified(&m.name, owner)));
                }
            }
            for c in &mut m.classes {
                if !m.serial.contains(&c.name) {
                    continue;
                }
                let mut owner_scope = scope.clone();
                owner_scope
                    .type_params
                    .extend(c.type_params.iter().map(|(n, _)| n.clone()));
                let mut owner_aliases = aliases.clone();
                for (name, _) in &c.type_params {
                    owner_aliases.remove(name);
                }
                let resolve = |ty: &TypeRef| {
                    let mut ty = ty.clone();
                    owner_scope.ty(&mut ty)?;
                    serial_derive::expand_aliases(ty, &owner_aliases, 0)
                };
                let helpers = serial_derive::class(c, &resolve)?;
                Arc::make_mut(&mut scope.declared).extend(helpers.iter().map(|f| f.name.clone()));
                m.functions.extend(helpers);
            }
            for e in &mut m.enums {
                if m.serial.contains(&e.name) {
                    serial_derive::enumeration(e)?;
                }
            }
        }
        // Resolving one function reads only the scope, so functions resolve
        // on several threads; the first error is still the first in source.
        // An editor check records what names refer to on this thread.
        let workers = if m.functions.len() < PARALLEL_FUNCTIONS || super::ide::active() {
            1
        } else {
            crate::parallel::workers()
        };
        let resolved = crate::parallel::map_mut(&mut m.functions, workers, |f| {
            scope.function(f).map_err(sendable)
        });
        if super::ide::active() {
            // A function whose body does not resolve keeps its signature, so
            // the functions that call it can still be checked.
            let mut failed = HashSet::default();
            for (f, result) in m.functions.iter_mut().zip(resolved) {
                if let Err(error) = result {
                    super::ide::recover(&*error);
                    f.body.clear();
                    f.defaults.clear();
                    if scope.function(f).is_err() {
                        failed.insert(f.name.clone());
                    } else {
                        super::ide::skip(&qualified(&m.name, &f.name));
                    }
                }
            }
            m.functions.retain(|f| !failed.contains(&f.name));
        } else {
            resolved
                .into_iter()
                .collect::<std::result::Result<(), _>>()
                .map_err(|e| -> Box<dyn Error> { e })?;
        }
        for f in &mut m.functions {
            let public = m.exports.contains(&f.name);
            if public {
                signature_public_types(f, &[], false, &mut result.public_api);
                super::ide::export_parameters(f);
            }
            qualify(&m.name, &mut f.name);
            if let Some(constant) = constants.get(&f.name) {
                f.name.clone_from(constant);
            }
        }
        for p in &mut m.protocols {
            let public = m.exports.contains(&p.name);
            p.name = qualified(&m.name, &p.name);
            let mut scope = scope.clone();
            scope
                .type_params
                .extend(p.type_params.iter().map(|(n, _)| n.clone()));
            let mut parameters = p.type_params.clone();
            parameters.push((p.name.clone(), None));
            for member in &mut p.associated {
                if let Some(bound) = &mut member.bound {
                    scope.ty(bound)?;
                }
                scope.type_params.push(member.name.clone());
                scope.associated_parameters.push(member.name.clone());
                parameters.push((member.name.clone(), member.bound.clone()));
            }
            result.access.protocols.insert(p.name.clone());
            result.access.types.insert(
                p.name.clone(),
                Access {
                    owner: p.at.source(),
                    public,
                },
            );
            for method in &mut p.methods {
                scope.function(method)?;
                if public {
                    let parameters: Vec<_> = parameters
                        .iter()
                        .chain(&method.type_params)
                        .cloned()
                        .collect();
                    for t in method
                        .inputs
                        .iter()
                        .map(|(_, t)| t)
                        .chain(std::iter::once(&method.output))
                        .chain(method.type_params.iter().filter_map(|(_, b)| b.as_ref()))
                    {
                        data_public_types(t, &parameters, &mut result.public_api);
                    }
                }
            }
        }
        for a in &mut m.declarations {
            if a.dimension && a.target.concrete.is_some() {
                result.access.types.insert(
                    qualified(&m.name, &a.name),
                    Access {
                        owner: a.at.source(),
                        public: m.exports.contains(&a.name),
                    },
                );
            }
            if let Some(Ty::ForeignPtr(name, _)) = a.target.concrete.as_deref() {
                result.access.types.insert(
                    name.to_string(),
                    Access {
                        owner: a.at.source(),
                        public: m.exports.contains(&a.name),
                    },
                );
            }
            scope.ty(&mut a.target)?;
            if m.exports.contains(&a.name) {
                result.public_api.push(a.target.clone());
            }
            a.name = qualified(&m.name, &a.name);
        }
        for e in &mut m.enums {
            let public = m.exports.contains(&e.name);
            e.name = qualified(&m.name, &e.name);
            result.access.enums.insert(e.name.clone());
            result.access.types.insert(
                e.name.clone(),
                Access {
                    owner: e.at.source(),
                    public,
                },
            );
            let mut scope = scope.clone();
            scope
                .type_params
                .extend(e.type_params.iter().map(|(n, _)| n.clone()));
            for bound in e.type_params.iter_mut().filter_map(|(_, b)| b.as_mut()) {
                scope.ty(bound)?;
            }
            for assertion in &mut e.asserts {
                scope.expr(&mut assertion.condition, &Locals::default())?;
                if let Some(message) = &mut assertion.message {
                    scope.expr(message, &Locals::default())?;
                }
            }
            if public {
                for bound in e.type_params.iter().filter_map(|(_, b)| b.as_ref()) {
                    for part in &bound.args {
                        data_public_types(part, &e.type_params, &mut result.public_api);
                    }
                }
            }
            for (_, fields) in &mut e.variants {
                for t in fields {
                    scope.ty(t)?;
                    if public {
                        data_public_types(t, &e.type_params, &mut result.public_api);
                    }
                }
            }
            for f in &mut e.methods {
                scope.function(f)?;
                let exposed = public && e.public_members.contains(&f.name);
                result.access.members.insert(
                    (e.name.clone(), f.name.clone()),
                    Access {
                        owner: e.at.source(),
                        public: exposed,
                    },
                );
                if exposed {
                    signature_public_types(f, &e.type_params, true, &mut result.public_api);
                    super::ide::export_parameters(f);
                }
            }
        }
        let workers = if m.classes.len() < PARALLEL_CLASSES || super::ide::active() {
            1
        } else {
            crate::parallel::workers()
        };
        crate::parallel::map_mut(&mut m.classes, workers, |c| {
            scope.class(c).map_err(sendable)
        })
        .into_iter()
        .collect::<std::result::Result<(), _>>()
        .map_err(|e| -> Box<dyn Error> { e })?;
        for c in &mut m.classes {
            let public = m.exports.contains(&c.name);
            c.name = qualified(&m.name, &c.name);
            if public {
                for bound in c.type_params.iter().filter_map(|(_, b)| b.as_ref()) {
                    for part in &bound.args {
                        data_public_types(part, &c.type_params, &mut result.public_api);
                    }
                }
            }
            result.access.types.insert(
                c.name.clone(),
                Access {
                    owner: c.at.source(),
                    public,
                },
            );
            let constructor = if c.methods.iter().any(|f| f.name == "__init__") {
                c.public_members.contains("__init__")
            } else {
                c.fields.iter().all(|(n, _)| c.public_members.contains(n))
            };
            result.access.members.insert(
                (c.name.clone(), "__new__".into()),
                Access {
                    owner: c.at.source(),
                    public: public && constructor,
                },
            );
            for (n, t) in &c.fields {
                let exposed = public && c.public_members.contains(n);
                result.access.members.insert(
                    (c.name.clone(), n.clone()),
                    Access {
                        owner: c.at.source(),
                        public: exposed,
                    },
                );
                if exposed {
                    data_public_types(t, &c.type_params, &mut result.public_api);
                }
            }
            for f in &c.methods {
                if f.output.arithmetic() {
                    result
                        .access
                        .arithmetic_methods
                        .insert(crate::record::method(&c.name, &f.name));
                }
                let exposed = public && c.public_members.contains(&f.name);
                result.access.members.insert(
                    (c.name.clone(), f.name.clone()),
                    Access {
                        owner: c.at.source(),
                        public: exposed,
                    },
                );
                if exposed {
                    signature_public_types(f, &c.type_params, true, &mut result.public_api);
                    super::ide::export_parameters(f);
                }
            }
        }
        if !m.name.starts_with("std.") {
            for (index, import) in m.imports.iter().enumerate() {
                let used = if index < module_count {
                    &scope.import_uses[&import.binding]
                } else {
                    &scope.block_imports[index - module_count].used
                };
                if !prelude_binding(&import.binding)
                    && import.binding != serial_derive::BINDING
                    && !used.load(std::sync::atomic::Ordering::Relaxed)
                {
                    result.warnings.push(crate::diagnostic::Warning::new(
                        crate::diagnostic::Lint::UnusedImport,
                        import.binding_at.position(),
                        format!("import binding `{}` is unused; remove it unless the import intentionally includes the module in checking", import.binding),
                    ));
                }
            }
        }
        result.functions.append(&mut m.functions);
        result.declarations.append(&mut m.declarations);
        result.enums.append(&mut m.enums);
        result.classes.append(&mut m.classes);
        result.protocols.append(&mut m.protocols);
    }
    result.dimension_names.shadows = std::mem::take(&mut *dimension_shadows.lock().unwrap());
    Ok(result)
}

impl MemberSite {
    pub(super) fn check_field(
        &self,
        access: &AccessMap,
        class: &str,
        name: &str,
        at: &Token,
    ) -> Result<()> {
        match self {
            Self::Ordinary(_) => check_member(access, class, name, at),
            Self::NewtypeArgument | Self::Storage => Ok(()),
        }
    }
}

pub(super) fn check_member(
    access: &AccessMap,
    class: &str,
    member: &str,
    at: &Token,
) -> Result<()> {
    check_member_at(access, class, member, at, at)
}

/// Protocol bounds check access in their defining module, but failures belong
/// to the call that supplied the concrete type, not to the bound declaration.
pub(super) fn check_member_at(
    access: &AccessMap,
    class: &str,
    member: &str,
    context: &Token,
    diagnostic: &Token,
) -> Result<()> {
    let class = class.split('[').next().unwrap();
    // Quantity accepts coherent values through its constructor, but keeps its
    // representation private. The field parameter enforces the storage type.
    if class == "Quantity" && member == "__new__" {
        return Ok(());
    }
    if class == "std.actor.HttpWorkers"
        && context.file.is_some()
        && context.file == access.http_worker_consumer
        && matches!(
            member,
            "attach_blocking"
                | "add_counter"
                | "counter_value"
                | "is_live"
                | "start"
                | "run"
                | "send"
                | "shutdown"
        )
    {
        return Ok(());
    }
    if let Some(rule) = access.members.get(&(class.into(), member.into()))
        && !rule.public
        && rule.owner != context.source()
    {
        if access.types.get(class).is_some_and(|ty| !ty.public) {
            let kind = if access.enums.contains(class) {
                "enum"
            } else {
                "class"
            };
            return Err(diagnostic.error(format!(
                    "{kind} `{class}` is private to its defining module; declare it `pub {kind}` to allow access to its public members from another module, including a generic function defined there"
                )));
        }
        if class == crate::mutex::CLASS {
            return Err(diagnostic.error(
                "a Mutex's fields are private; reach its value with `with mutex.lock() as value:`",
            ));
        }
        if crate::op::IntegerDomain::named(class).is_some() || class == "Bounded" {
            return Err(diagnostic.error(if member == "__new__" && class == "Bounded" {
                "a `Bounded` comes from an in-range integer literal where one is expected, from `Bounded.from(value)` when the compiler proves the value's range, or from `Bounded.try_from(value)?`".to_string()
            } else if member == "__new__" {
                format!("a `{class}` comes from {} integer literal where one is expected, or from `{class}.try_from(value)?`", if class == "NonZero" { "a nonzero" } else { "an in-domain" })
            } else {
                format!("a `{class}`'s field is private; read its integer with `.get()`")
            }));
        }
        return Err(diagnostic.error(format!(
                "`{class}.{member}` is private to its defining module; declare the member public to allow access from another module"
            )));
    }
    Ok(())
}

/// Collects the public-API types of a function signature: its inputs (minus
/// the receiver for methods), output, and type-parameter bounds. Callable
/// bounds contribute their argument and return types rather than the bound
/// itself. Protocol methods keep their own walk, which passes bounds whole.
fn signature_public_types(
    f: &Function,
    owner_params: &[(String, Option<TypeRef>)],
    skip_receiver: bool,
    out: &mut Vec<TypeRef>,
) {
    let params: Vec<_> = owner_params.iter().chain(&f.type_params).cloned().collect();
    for t in f
        .inputs
        .iter()
        .skip(usize::from(skip_receiver))
        .map(|(_, t)| t)
        .chain(std::iter::once(&f.output))
    {
        data_public_types(t, &params, out);
    }
    for bound in f.type_params.iter().filter_map(|(_, b)| b.as_ref()) {
        if matches!(bound.name.as_deref(), Some("Callable" | "OnceCallable")) {
            for part in &bound.args {
                data_public_types(part, &params, out);
            }
        } else {
            data_public_types(bound, &params, out);
        }
    }
}

fn data_public_types(t: &TypeRef, params: &[(String, Option<TypeRef>)], out: &mut Vec<TypeRef>) {
    if t.value_expression().is_some() {
        return;
    }
    if t.name
        .as_deref()
        .is_some_and(|name| name.starts_with("$exponent:"))
    {
        return;
    }
    fn mentions(t: &TypeRef, params: &[(String, Option<TypeRef>)]) -> bool {
        t.projection()
            || params.iter().any(|(n, _)| t.name.as_ref() == Some(n))
            || t.args.iter().any(|t| mentions(t, params))
    }
    if t.projection() || params.iter().any(|(n, _)| t.name.as_ref() == Some(n)) {
        return;
    }
    if !mentions(t, params) {
        out.push(t.clone());
    } else {
        if t.name.as_ref().is_some_and(|n| {
            !builtin(n)
                && n != crate::atomic::ATOMIC
                && !dimensions::syntax(n)
                && !matches!(n.as_str(), "&" | "&mut" | "|" | VIEW_TYPE | MUT_VIEW_TYPE)
        }) {
            let mut head = t.clone();
            head.args.clear();
            out.push(head);
        }
        for arg in &t.args {
            data_public_types(arg, params, out);
        }
    }
}

pub(super) fn check_api(refs: &[TypeRef], aliases: &TypeAliases, access: &AccessMap) -> Result<()> {
    fn visible(ty: &Ty, at: &Token, access: &AccessMap, aliases: &TypeAliases) -> Result<()> {
        if let Ty::Dimension(d) = ty {
            for base in d.bases() {
                if access
                    .types
                    .get(base.name.as_ref())
                    .is_some_and(|rule| !rule.public)
                {
                    return Err(at.error(format!(
                        "public signature exposes private dimension `{}`",
                        base.name
                    )));
                }
            }
            return Ok(());
        }
        if let Some((name, arguments)) = aliases.data.arguments(ty) {
            if access.types.get(&name).is_some_and(|rule| !rule.public) {
                return Err(at.error(format!("public signature exposes private type `{name}`")));
            }
            for argument in arguments.iter().filter_map(Argument::as_type) {
                visible(argument, at, access, aliases)?;
            }
            return Ok(());
        }
        let nominal = match ty {
            Ty::Class(c) => Some(&*c.name),
            Ty::Enum(e) => Some(&*e.name),
            Ty::ForeignPtr(name, _) => Some(name.as_ref()),
            _ => None,
        };
        if let Some(name) = nominal
            && let Some(rule) = access.types.get(name)
        {
            if !rule.public {
                return Err(at.error(format!("public signature exposes private type `{name}`")));
            }
            return Ok(());
        }
        match ty {
            Ty::BoxedProtocol(protocol) => {
                if access
                    .types
                    .get(&protocol.name)
                    .is_some_and(|rule| !rule.public)
                {
                    return Err(at.error(format!(
                        "public signature exposes private protocol `{}`",
                        protocol.name
                    )));
                }
                for ty in protocol.arguments.iter().chain(
                    protocol
                        .methods
                        .iter()
                        .flat_map(|m| m.signature.inputs.iter().chain(m.signature.output.iter())),
                ) {
                    visible(ty, at, access, aliases)?;
                }
            }
            Ty::Closure(t) => {
                for ty in t.signature.inputs.iter().chain(t.signature.output.iter()) {
                    visible(ty, at, access, aliases)?;
                }
            }
            Ty::Callable(sig) | Ty::BoxedCallable(sig, _) => {
                for ty in sig.inputs.iter().chain(sig.output.iter()) {
                    visible(ty, at, access, aliases)?;
                }
            }
            Ty::Array(t, _)
            | Ty::Slots(t, _)
            | Ty::List(t)
            | Ty::Clist(t)
            | Ty::Set(t)
            | Ty::Ref(t, _)
            | Ty::Channel(t, _)
            | Ty::Future(t)
            | Ty::Box(t)
            | Ty::Shared(t) => visible(t, at, access, aliases)?,
            Ty::Generator(t) => visible(&t.element, at, access, aliases)?,
            Ty::Dict(k, v) => {
                visible(k, at, access, aliases)?;
                visible(v, at, access, aliases)?;
            }
            Ty::Enum(e) => {
                for t in e.get().variants.iter().flat_map(|v| &v.fields) {
                    visible(t, at, access, aliases)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    for t in refs {
        if let Some(name) = t
            .name
            .as_ref()
            .filter(|n| aliases.data.contains(n) && t.args.is_empty())
        {
            if access.types.get(name).is_some_and(|rule| !rule.public) {
                return Err(t
                    .at
                    .error(format!("public signature exposes private type `{name}`")));
            }
            continue;
        }
        if generics::builtin_bound(t).is_some() && t.args.is_empty() {
            continue;
        }
        if let Some(name) = t.name.as_ref().filter(|n| access.protocols.contains(*n)) {
            if !access.types[name].public {
                return Err(t.at.error(format!(
                    "public signature exposes private protocol `{name}`"
                )));
            }
            for argument in &t.args {
                if let Some(ty) = argument.resolve(aliases)? {
                    visible(&ty, &argument.at, access, aliases)?;
                }
            }
            continue;
        }
        if let Some(ty) = t.resolve_argument(aliases)? {
            visible(&ty, &t.at, access, aliases)?;
        }
    }
    Ok(())
}

/// The diagnostic for an export that a later release removed, naming its
/// replacement.
fn removed_export(module: &str, item: &str) -> Option<String> {
    (module == "std.bytes" && item == "ByteSource").then(|| {
        "`std.bytes.ByteSource` was removed: operations that read bytes take a \
         `&[u8]` view. Declare the parameter as `source: &[u8]` and pass `&buffer`, \
         `&buffer[a:b]` or a `b\"...\"` literal"
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a parse produced, as far as two parses of one module can differ.
    /// None when the parser asked for a token it was not holding.
    fn outcome(source: &str, lookahead: usize) -> Option<std::result::Result<Vec<String>, String>> {
        match parse_buffered(source, None, "m".into(), lookahead, false) {
            Ok(None) => None,
            Ok(Some((module, _))) => Some(Ok(module
                .functions
                .iter()
                .map(|f| format!("{}/{}/{}", f.name, f.inputs.len(), f.body.len()))
                .chain(module.classes.iter().map(|c| c.name.clone()))
                .chain(module.enums.iter().map(|e| e.name.clone()))
                .collect())),
            Err(e) => Some(Err(e.to_string())),
        }
    }

    /// Plenty files and the book's code fences under `dir`. Fences in other
    /// languages are kept: they are modules that fail to parse.
    fn sources(dir: &Path, out: &mut Vec<(std::path::PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let extension = path.extension().and_then(|e| e.to_str());
            if path.is_dir() {
                sources(&path, out);
            } else if crate::source_path::is_module(&path) {
                let text = std::fs::read_to_string(&path).unwrap();
                out.push((path, text));
            } else if extension == Some("md") {
                let text = std::fs::read_to_string(&path).unwrap();
                let mut fence: Option<String> = None;
                for line in text.lines() {
                    let delimiter = line.trim_start().starts_with("```");
                    match &mut fence {
                        Some(code) if delimiter => {
                            out.push((path.clone(), std::mem::take(code)));
                            fence = None;
                        }
                        Some(code) => {
                            code.push_str(line);
                            code.push('\n');
                        }
                        None if delimiter => fence = Some(String::new()),
                        None => {}
                    }
                }
            }
        }
    }

    /// Whether loading `source` adds `std.bytes` to the program.
    fn loads_bytes(source: &str) -> bool {
        single(source)
            .unwrap()
            .standard_sources
            .iter()
            .any(|path| path.ends_with("bytes.plenty"))
    }

    #[test]
    fn slices_load_std_bytes_only_when_a_bytes_value_can_exist() {
        let list = "def main() -> ():\n    xs = [1, 2]\n    ys = xs[1:]\n";
        assert!(!loads_bytes(list));
        let mention = "def f(b: bytes) -> i64:\n    return b.len()\n";
        assert!(!loads_bytes(mention));
        assert!(loads_bytes("def main() -> ():\n    ys = b\"ab\"[1:]\n"));
        assert!(loads_bytes("def f(b: bytes) -> ():\n    ys = b[1:]\n"));
        assert!(loads_bytes(
            "def f(source: &[u8]) -> bool:\n    source.isascii()\n"
        ));
        assert!(loads_bytes(
            "def f(source: &str) -> bool:\n    source.as_bytes().isascii()\n"
        ));
        assert!(loads_bytes("def f() -> bool:\n    b\"ABC\".isascii()\n"));
    }

    /// Every repository module goes to one of this many cases, which the
    /// harness runs in parallel (issue #412). The `#[values]` list below
    /// must name every shard from 0 to this count.
    const PARSE_SHARDS: usize = 8;

    #[rstest::rstest]
    fn parsing_item_by_item_matches_parsing_with_every_token(
        #[values(0, 1, 2, 3, 4, 5, 6, 7)] shard: usize,
    ) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut modules = Vec::new();
        for dir in ["examples", "stdlib", "tests", "book/src"] {
            sources(&root.join(dir), &mut modules);
        }
        assert!(modules.len() > 500, "found {} modules", modules.len());
        // Sorting by path makes the split independent of directory order; a
        // stable sort keeps one page's fences in order.
        modules.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, module) in modules.iter().skip(shard).step_by(PARSE_SHARDS) {
            // A module cut off after a line is one that ends inside an item.
            let lines: Vec<usize> = module.match_indices('\n').map(|(i, _)| i + 1).collect();
            let step = lines.len() / 40 + 1;
            for &cut in lines.iter().step_by(step).chain([&module.len()]) {
                let source = &module[..cut];
                let whole = outcome(source, usize::MAX).expect("every token is held");
                // A module that needed more than LOOKAHEAD would be parsed
                // twice and hold all its tokens: issue #54.
                assert_eq!(outcome(source, LOOKAHEAD), Some(whole.clone()), "{source}");
                if let Some(narrow) = outcome(source, 0) {
                    assert_eq!(narrow, whole, "{source}");
                }
            }
        }
    }

    #[test]
    fn a_missing_block_is_reported_at_the_next_item() {
        let source = "def f() -> i64:\ndef g() -> i64:\n    1\n";
        assert_eq!(outcome(source, 0), None);
        let whole = outcome(source, usize::MAX).unwrap();
        assert_eq!(whole, Err("2:1: expected an indented block".into()));
        assert_eq!(outcome(source, LOOKAHEAD), Some(whole));
    }

    #[test]
    fn stacked_annotations_stay_within_the_lookahead() {
        for source in [
            "@newtype\n@copy\nclass A:\n",
            "@copy\n@newtype\nclass A:\n    x: i64\n@newtype\n@copy\nclass B:\n    x: i64\n",
        ] {
            let whole = outcome(source, usize::MAX).unwrap();
            assert_eq!(outcome(source, LOOKAHEAD), Some(whole), "{source}");
        }
    }

    #[test]
    fn a_lexical_error_precedes_an_earlier_syntax_error() {
        let source = "def f( -> i64:\n    1\n\ndef g() -> i64:\n    $\n";
        let whole = outcome(source, usize::MAX).unwrap();
        assert_eq!(whole, Err("5:5: unexpected character `$`".into()));
        assert_eq!(outcome(source, LOOKAHEAD), Some(whole));
    }

    #[test]
    fn an_item_ends_at_the_left_margin_outside_brackets() {
        let source = "def f(\na: i64,\n) -> i64:\n    a + (\n1\n)\n# note\n\n    # note\ndef g() -> i64:\n    2";
        let mut lexer = Lexer::new(source);
        let mut items = Vec::new();
        while !lexer.done {
            let mut tokens = VecDeque::new();
            lexer.item(&mut tokens).unwrap();
            items.push(tokens.len());
        }
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!(
            outcome(source, LOOKAHEAD),
            Some(Ok(vec!["f/1/1".into(), "g/0/1".into()]))
        );
    }

    #[test]
    fn every_embedded_standard_module_checks_all_concrete_bodies() {
        // Because ordinary builds lower embedded `std` functions lazily on
        // demand (issue #1112), eagerly lower and check every concrete body
        // across all embedded `std` modules here so regressions cannot hide.
        // Retained-allocator modules are checked separately from actor modules
        // because the whole-program allocator/actor exclusion forbids combining
        // them in one program.
        let (alloc_modules, other_modules): (Vec<_>, Vec<_>) = STANDARD_MODULES
            .iter()
            .map(|module| module.name)
            .partition(|name| *name == "std.alloc" || *name == "std.experimental.alloc");
        for group in [&alloc_modules, &other_modules] {
            let mut source = String::new();
            for (index, module) in group.iter().enumerate() {
                source.push_str(&format!("import {module} as m{index}\n"));
            }
            source.push_str("\ndef main() -> ():\n    pass\n");
            let mut heap = Heap::default();
            let program = crate::frontend::compile_eager_std(&source, &mut heap)
                .unwrap_or_else(|error| panic!("eager std lowering failed: {error}"));
            program
                .check()
                .unwrap_or_else(|error| panic!("eager std IR/ownership check failed: {error}"));
        }
    }

    #[test]
    fn multi_part_standard_location_mapping_handles_empty_parts_and_eof() {
        let root = crate::sysroot::stdlib_dir().unwrap();
        let part0 = root
            .join("std/actor/http/server.plenty")
            .canonicalize()
            .unwrap();
        let part1 = root
            .join("internal/actor_http_workers.plenty")
            .canonicalize()
            .unwrap();
        let std_path = "std/actor/http/server.plenty";

        // Part 0 has 2 lines, Part 1 has 3 lines.
        let mut overlay = HashMap::default();
        overlay.insert(part0.clone(), "a\nb\n".to_owned());
        overlay.insert(part1.clone(), "c\nd\ne\n".to_owned());

        // Line 2 is the end of part 0; line 3 is line 1 of part 1 (never line 3 of part 0).
        let (p, l) = standard_location_to_disk(std_path, 2, Some(&overlay)).unwrap();
        assert_eq!((p.canonicalize().unwrap(), l), (part0.clone(), 2));
        let (p, l) = standard_location_to_disk(std_path, 3, Some(&overlay)).unwrap();
        assert_eq!((p.canonicalize().unwrap(), l), (part1.clone(), 1));
        // EOF on the final part (combined line 6) maps to line 4 of part 1, not line 1.
        let (p, l) = standard_location_to_disk(std_path, 6, Some(&overlay)).unwrap();
        assert_eq!((p.canonicalize().unwrap(), l), (part1.clone(), 4));

        // An empty part 0 contributes 0 lines in both directions.
        overlay.insert(part0.clone(), String::new());
        let (file, combined) = disk_location_to_standard(&part1, 1, Some(&overlay)).unwrap();
        assert_eq!(file, super::ide::File::Standard(std_path.to_owned()));
        assert_eq!(combined, 1);
        let (p, l) = standard_location_to_disk(std_path, 1, Some(&overlay)).unwrap();
        assert_eq!((p.canonicalize().unwrap(), l), (part1, 1));
    }
}

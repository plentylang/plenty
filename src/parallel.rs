//! Ordered fan-out over the cores the process may use. Results return in
//! input order, so nothing derived from them depends on the worker count.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Helpers recurse over nested blocks like the main thread, whose usual stack
/// is this size; the default for a spawned thread is a quarter of it.
pub(crate) const HELPER_STACK_BYTES: usize = 8 << 20;

/// One worker per processor the process may run on, so restricting its CPU
/// affinity restricts the workers. There is no option to change it.
pub(crate) fn workers() -> usize {
    #[cfg(test)]
    if let Some(workers) = WORKERS.get() {
        return workers;
    }
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

#[cfg(test)]
thread_local! {
    static WORKERS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Run `work` with phases started on this thread using `workers` threads.
#[cfg(test)]
pub(crate) fn with_workers<T>(workers: usize, work: impl FnOnce() -> T) -> T {
    let previous = WORKERS.replace(Some(workers));
    let result = work();
    WORKERS.set(previous);
    result
}

/// `work(i)` for every `i` below `len`, in index order.
pub(crate) fn map<T: Send>(len: usize, workers: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= len {
                break done;
            }
            done.push((i, work(i)));
        }
    };
    let mut done = std::thread::scope(|scope| {
        // The calling thread is the remaining worker, so a helper that cannot
        // be spawned only costs speed.
        let helpers: Vec<_> = (1..workers.min(len))
            .filter_map(|_| {
                std::thread::Builder::new()
                    .stack_size(HELPER_STACK_BYTES)
                    .spawn_scoped(scope, run)
                    .ok()
            })
            .collect();
        let mut done = run();
        for helper in helpers {
            done.extend(
                helper
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
        done
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

/// `work(item)` for every item of `items`, in order. Items are handed out in
/// runs, so a cheap `work` costs little more than a serial loop.
pub(crate) fn map_mut<T: Send, R: Send>(
    items: &mut [T],
    workers: usize,
    work: impl Fn(&mut T) -> R + Sync,
) -> Vec<R> {
    let run = items.len().div_ceil(workers.max(1) * 16).max(1);
    let runs: Vec<Mutex<&mut [T]>> = items.chunks_mut(run).map(Mutex::new).collect();
    map(runs.len(), workers, |i| {
        // Each run is locked once, by the worker that took its index.
        let mut run = runs[i].lock().unwrap_or_else(PoisonError::into_inner);
        run.iter_mut().map(&work).collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    /// Programs with several errors, each found by a phase that runs on
    /// several threads.
    fn multi_error_programs() -> Vec<String> {
        // Frame validation: every generator from `gen0` to about `gen46`
        // fails, and those nearer the end of the chain fail differently, by
        // size rather than nesting (issue #126).
        let mut chain = String::new();
        for i in 0..70 {
            let next = i + 1;
            chain.push_str(&format!("def gen{i}() -> Generator[i64]:\n    source = gen{next}()\n    callback = def once [mut source]() -> i64:\n        next(source).unwrap()\n    yield callback()\n"));
        }
        chain
            .push_str("def gen70() -> Generator[i64]:\n    yield 1\ndef main() -> ():\n    pass\n");
        // Name resolution of functions and of classes, above the size where
        // it runs on several threads.
        let unit = |i: usize, ty: &str| format!("def work{i}(x: {ty}) -> i64:\n    {i}\n");
        let class = |i: usize, ty: &str| {
            format!("class Point{i}:\n    x: {ty}\n    def get(self) -> i64:\n        {i}\n")
        };
        let broken = |units: usize, unit: &dyn Fn(usize, &str) -> String, broken: &[usize]| {
            let mut source: String = (0..units)
                .map(|i| {
                    unit(
                        i,
                        if broken.contains(&i) {
                            "Missing"
                        } else {
                            "i64"
                        },
                    )
                })
                .collect();
            source.push_str("def main() -> ():\n    pass\n");
            source
        };
        vec![
            chain,
            broken(600, &unit, &[500, 7, 300]),
            broken(200, &class, &[150, 30]),
        ]
    }

    #[test]
    fn diagnostics_do_not_depend_on_the_worker_count() {
        for source in multi_error_programs() {
            let check = |workers| {
                super::with_workers(workers, || crate::check_source(&source))
                    .unwrap_err()
                    .to_string()
            };
            let serial = check(1);
            // Scheduling differs between runs; every run must agree.
            for _ in 0..8 {
                for workers in [2, 8] {
                    assert_eq!(check(workers), serial, "{workers} workers");
                }
            }
        }
        let chain = &multi_error_programs()[0];
        let error = crate::check_source(chain).unwrap_err().to_string();
        assert!(error.contains("nesting exceeds"), "{error}");
    }

    #[test]
    fn mutable_results_keep_input_order_for_every_worker_count() {
        for workers in [0, 1, 3, 8] {
            let mut items: Vec<usize> = (0..1000).collect();
            let results = super::map_mut(&mut items, workers, |n| {
                *n *= 2;
                *n + 1
            });
            assert!(items.iter().enumerate().all(|(i, &n)| n == 2 * i));
            assert!(results.iter().enumerate().all(|(i, &n)| n == 2 * i + 1));
        }
        assert!(super::map_mut(&mut [0u8; 0], 8, |n| *n).is_empty());
    }

    #[test]
    fn results_keep_input_order_for_every_worker_count() {
        for workers in [0, 1, 2, 8, 64] {
            let squares = super::map(1000, workers, |i| i * i);
            assert!(squares.iter().enumerate().all(|(i, &n)| n == i * i));
            assert_eq!(squares.len(), 1000);
        }
        assert!(super::map(0, 8, |i| i).is_empty());
    }

    #[test]
    fn imported_module_parsing_does_not_depend_on_the_worker_count() {
        // 1. Multiple broken wave-1 siblings: DFS error order must match serial
        // parsing for every worker count.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("main.plenty"),
            "import good\nimport bad_a\nimport bad_b\ndef main() -> ():\n    pass\n",
        )
        .unwrap();
        std::fs::write(
            root.join("good.plenty"),
            "import leaf\npub def ok() -> i64:\n    leaf.val()\n",
        )
        .unwrap();
        std::fs::write(root.join("leaf.plenty"), "pub def val() -> i64:\n    1\n").unwrap();
        std::fs::write(root.join("bad_a.plenty"), "pub def f( -> i64:\n    1\n").unwrap();
        std::fs::write(root.join("bad_b.plenty"), "pub def g( -> i64:\n    2\n").unwrap();
        let entry = root.join("main.plenty");
        let check = |workers| {
            super::with_workers(workers, || crate::check_file(&entry, Some(root)))
                .unwrap_err()
                .to_string()
        };
        let serial = check(1);
        assert!(serial.contains("bad_a.plenty"), "{serial}");
        for _ in 0..8 {
            for workers in [2, 4, 8] {
                assert_eq!(check(workers), serial, "{workers} workers (multi-error)");
            }
        }

        // 2. Wave-2 error in an earlier DFS branch must beat a wave-1 error in
        // a later DFS branch.
        let deep = tempfile::tempdir().unwrap();
        let droot = deep.path();
        std::fs::write(
            droot.join("main.plenty"),
            "import good\nimport bad_sibling\ndef main() -> ():\n    pass\n",
        )
        .unwrap();
        std::fs::write(
            droot.join("good.plenty"),
            "import bad_leaf\npub def ok() -> i64:\n    bad_leaf.val()\n",
        )
        .unwrap();
        std::fs::write(
            droot.join("bad_leaf.plenty"),
            "pub def val( -> i64:\n    1\n",
        )
        .unwrap();
        std::fs::write(
            droot.join("bad_sibling.plenty"),
            "pub def other( -> i64:\n    2\n",
        )
        .unwrap();
        let dentry = droot.join("main.plenty");
        let check_deep = |workers| {
            super::with_workers(workers, || crate::check_file(&dentry, Some(droot)))
                .unwrap_err()
                .to_string()
        };
        let serial_deep = check_deep(1);
        assert!(serial_deep.contains("bad_leaf.plenty"), "{serial_deep}");
        for _ in 0..8 {
            for workers in [2, 4, 8] {
                assert_eq!(
                    check_deep(workers),
                    serial_deep,
                    "{workers} workers (wave-2 beats wave-1)"
                );
            }
        }

        // 3. Imported module with an embedded script manifest reports the exact
        // same diagnostic across worker counts.
        let manifest_dir = tempfile::tempdir().unwrap();
        let mroot = manifest_dir.path();
        std::fs::write(
            mroot.join("main.plenty"),
            "import helper\nimport bad_manifest\ndef main() -> ():\n    pass\n",
        )
        .unwrap();
        std::fs::write(mroot.join("helper.plenty"), "pub def ok() -> i64:\n    1\n").unwrap();
        std::fs::write(
            mroot.join("bad_manifest.plenty"),
            "---plenty\n[package]\nname = \"x\"\n---\npub def bad() -> i64:\n    1\n",
        )
        .unwrap();
        let mentry = mroot.join("main.plenty");
        let check_manifest = |workers| {
            super::with_workers(workers, || crate::check_file(&mentry, Some(mroot)))
                .unwrap_err()
                .to_string()
        };
        let serial_manifest = check_manifest(1);
        assert!(
            serial_manifest.contains("imported modules cannot carry script manifests"),
            "{serial_manifest}"
        );
        for _ in 0..4 {
            for workers in [2, 4, 8] {
                assert_eq!(
                    check_manifest(workers),
                    serial_manifest,
                    "{workers} workers (manifest)"
                );
            }
        }

        // 4. Transitive cycle alongside a broken sibling: cycle in earlier DFS
        // branch must win over later syntax error.
        let cyc = tempfile::tempdir().unwrap();
        let croot = cyc.path();
        std::fs::write(
            croot.join("main.plenty"),
            "import a\nimport broken\ndef main() -> ():\n    pass\n",
        )
        .unwrap();
        std::fs::write(croot.join("a.plenty"), "import b\n").unwrap();
        std::fs::write(croot.join("b.plenty"), "import a\n").unwrap();
        std::fs::write(croot.join("broken.plenty"), "def (:\n").unwrap();
        let centry = croot.join("main.plenty");
        let check_cycle = |workers| {
            super::with_workers(workers, || crate::check_file(&centry, Some(croot)))
                .unwrap_err()
                .to_string()
        };
        let serial_cycle = check_cycle(1);
        assert!(serial_cycle.contains("circular import"), "{serial_cycle}");
        for _ in 0..8 {
            for workers in [2, 4, 8] {
                assert_eq!(
                    check_cycle(workers),
                    serial_cycle,
                    "{workers} workers (cycle)"
                );
            }
        }

        // 5. Source-only compilation with multiple std imports (`modules::single`
        // with empty package list) succeeds for all worker counts.
        let std_source =
            "import std.json\nimport std.csv\nimport std.url\ndef main() -> ():\n    pass\n";
        for workers in [1, 2, 4, 8] {
            super::with_workers(workers, || crate::check_source(std_source))
                .unwrap_or_else(|e| panic!("{workers} workers check_source failed: {e}"));
        }

        // 6. Valid multi-module + stdlib graph produces byte-identical object
        // artifacts across worker counts.
        let ok_dir = tempfile::tempdir().unwrap();
        let ok_root = ok_dir.path();
        for i in 0..6 {
            std::fs::write(
                ok_root.join(format!("m{i}.plenty")),
                format!("pub def f() -> i64:\n    {i}\n"),
            )
            .unwrap();
        }
        std::fs::write(
            ok_root.join("main.plenty"),
            "import std.json\nimport std.csv\nimport m0\nimport m1\nimport m2\nimport m3\nimport m4\nimport m5\ndef main() -> ():\n    unchecked:\n        total = m0.f() + m1.f() + m2.f() + m3.f() + m4.f() + m5.f()\n        _ = total\n",
        )
        .unwrap();
        let ok_entry = ok_root.join("main.plenty");
        let options = crate::CompileOptions {
            cache: crate::cache::CacheMode::Off,
            program_cache: false,
            ..crate::CompileOptions::default()
        };
        let emit = |workers| {
            let out = ok_root.join(format!("out_{workers}.o"));
            super::with_workers(workers, || {
                crate::codegen::compile_file_to_object_with_options(
                    &ok_entry,
                    &out,
                    Some(ok_root),
                    &options,
                )
            })
            .unwrap_or_else(|e| panic!("{workers} workers emit failed: {e}"));
            std::fs::read(&out).unwrap()
        };
        let serial_obj = emit(1);
        for workers in [2, 4, 8] {
            assert_eq!(emit(workers), serial_obj, "{workers} workers object bytes");
        }
    }
}

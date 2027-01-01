"""Exercise Linux release preparation and packaging without a foreign libc."""
import importlib.util
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("release_matrix", ROOT / "scripts/release/matrix.py")
matrix = importlib.util.module_from_spec(spec)
spec.loader.exec_module(matrix)


def job(workflow, name):
    return re.search(rf"^  {name}:\n(.*?)(?=^  [a-z][a-z-]*:|\Z)",
                     workflow, re.M | re.S).group(1)


class LinuxReleasePhases(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.release = self.root / "scripts/release"
        self.release.mkdir(parents=True)
        for name in ("build.sh", "target.sh", "toolchain.env"):
            shutil.copy2(ROOT / "scripts/release" / name, self.release / name)
        (self.release / "install-nextest.sh").write_text("")
        self.tools = self.root / "tools"
        self.tools.mkdir()
        self.log = self.root / "calls"
        self.stub("ldd", 'echo "ldd (GNU libc) ${FAKE_GLIBC:-2.28}"\n')
        self.stub("rustc", '''case "$1" in
    -vV) echo "host: ${FAKE_HOST:-aarch64-unknown-linux-gnu}" ;;
    --print) echo /stub/sysroot ;;
    *) echo 'rustc fixture' ;;
esac
''')
        self.stub("cc", 'if [ "$1" = -print-prog-name=ld ]; then echo "$FAKE_BIN/ld"; else echo "cc fixture"; fi\n')
        self.stub("ld", 'echo "GNU ld fixture"\n')
        self.stub("rustup", 'echo "rustup $*" >> "$CALL_LOG"\n')
        self.stub("cargo", '''echo "cargo $*|$RUSTUP_TOOLCHAIN|$RUSTFLAGS|$PLENTY_RUNTIME_RUSTFLAGS|$CFLAGS" >> "$CALL_LOG"
echo "$CARGO_TARGET_DIR" > "$CALL_LOG.target"
if [ "${FAIL_STAGE:-}" = "$1" ]; then exit 9; fi
install_plenty_stub() {
    mkdir -p "$1"
    cat > "$1/plenty" <<'STUB'
#!/usr/bin/env bash
echo "plenty $*" >> "$CALL_LOG"
if [ "${FAIL_STAGE:-}" = stage-runtime ]; then exit 9; fi
if [ "${1:-}" = --stage-runtime ]; then
    mkdir -p "$2"
    echo "staged-runtime" > "$2/libplenty_runtime.a"
fi
STUB
    chmod +x "$1/plenty"
}
if [ "$1" = build ]; then
    install_plenty_stub "$CARGO_TARGET_DIR/release"
elif [ "$1" = nextest ] && [ "${2:-}" = archive ]; then
    install_plenty_stub "$CARGO_TARGET_DIR/ci"
fi
''')
        self.stub("python3", '''echo "engine $*" >> "$CALL_LOG"
if [ "${FAIL_STAGE:-}" = engine ]; then exit 9; fi
''')
        for name in ("check-elf.sh", "package.sh"):
            path = self.release / name
            path.write_text(f'#!/usr/bin/env bash\necho "{name} $*" >> "$CALL_LOG"\n'
                            f'if [ "${{FAIL_STAGE:-}}" = "{name}" ]; then exit 9; fi\n')
            path.chmod(0o755)
        self.env = {**os.environ, "PATH": str(self.tools) + os.pathsep + os.environ["PATH"],
                    "FAKE_BIN": str(self.tools), "CALL_LOG": str(self.log),
                    "PLENTY_RELEASE_TARGET": "aarch64-unknown-linux-gnu",
                    "CARGO_TARGET_DIR": str(self.root / "builds"), "CARGO_HOME": str(self.root / "cargo")}

    def stub(self, name, body):
        path = self.tools / name
        path.write_text("#!/usr/bin/env bash\nset -eu\n" + body)
        path.chmod(0o755)

    def run_build(self, *args):
        return subprocess.run(["bash", str(self.release / "build.sh"),
                               "--out-dir", str(self.root / "dist"), *args],
                              env=self.env, cwd=self.root, capture_output=True, text=True)

    def calls(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def test_prepare_builds_audits_and_runs_full_suite_without_engines(self):
        result = self.run_build("--phase", "prepare", "--test")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertEqual(len(calls), 5)
        self.assertIn("cargo build --locked --release --bins", calls[1])
        self.assertTrue(calls[2].startswith("check-elf.sh "))
        self.assertIn("--stage-runtime", calls[3])
        self.assertIn("cargo test --locked --workspace --all-features --profile ci", calls[4])
        self.assertIn("|-C target-cpu=generic|-C target-cpu=generic|-march=armv8-a -mtune=generic", calls[1])

    def test_test_phases_build_once_and_run_one_shard(self):
        archive = self.root / "dist/tests/tests.tar.zst"
        crate = self.root / "cargo/registry/cache/crate"
        crate.parent.mkdir(parents=True)
        (self.root / "cargo/registry/index").mkdir()
        crate.write_text("")
        flags = "|-C target-cpu=generic|-C target-cpu=generic|-march=armv8-a -mtune=generic"
        result = self.run_build("--phase", "test-build")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertEqual(len(calls), 3)
        self.assertIn("cargo nextest archive --locked --workspace --all-features --cargo-profile ci "
                      f"--archive-file {archive}", calls[0])
        self.assertEqual(calls[1], f"plenty --stage-runtime {self.root / 'dist/tests/lib/plenty'}")
        self.assertIn("cargo test --locked --workspace --all-features --profile ci --doc", calls[2])
        self.assertTrue(all(call.endswith(flags) for call in (calls[0], calls[2])), calls)
        self.assertTrue((self.root / "dist/tests/lib/plenty/libplenty_runtime.a").is_file())
        target = Path(Path(f"{self.log}.target").read_text().strip())

        self.log.unlink()
        crate.unlink()
        shutil.rmtree(target)
        result = self.run_build("--phase", "test-run", "--shard", "2/3")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertEqual(calls[0], "rustup component add rustfmt clippy")
        self.assertTrue(crate.exists())
        self.assertEqual((target / "ci/lib/plenty/libplenty_runtime.a").read_text().strip(), "staged-runtime")
        self.assertIn("cargo nextest run --profile ci --partition slice:2/3 "
                      f"--archive-file {archive} --extract-to {target.parent}", calls[1])
        self.assertTrue(calls[1].endswith(flags), calls[1])
        # nextest does not create the directory it extracts into.
        self.assertTrue(target.is_dir())
        # The archive unpacks as `target`, where the tests look for the compiler.
        self.assertEqual(target.name, "target")

        for args, stage in ((("test-build",), "nextest"), (("test-build",), "stage-runtime"),
                            (("test-build",), "test"), (("test-run", "--shard", "1/1"), "nextest")):
            with self.subTest(args=args, failure=stage):
                self.env["FAIL_STAGE"] = stage
                self.assertEqual(self.run_build("--phase", *args).returncode, 9)

    def test_engine_phase_validates_only_selected_engine_without_compiler(self):
        for name in ("dataframe", "linalg"):
            with self.subTest(engine=name):
                self.log.unlink(missing_ok=True)
                result = self.run_build("--phase", "engine", "--engine", name,
                                        "--test", "--engine-workspace-targets")
                self.assertEqual(result.returncode, 0, result.stderr)
                calls = self.calls()
                self.assertEqual(len(calls), 2)
                self.assertIn(f"scripts/build_native_engine.py {name}", calls[1])
                self.assertIn(f"--target-dir {self.root}/plenty-{name}/target", calls[1])
                self.assertIn("--validate", calls[1])

    def test_package_uses_caller_relative_engine_directory_without_compiling(self):
        (self.root / "engines").mkdir()
        result = self.run_build("--phase", "package", "--engine-dir", "engines")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertEqual(len(calls), 1)
        self.assertTrue(calls[0].startswith("package.sh "))
        for name in ("dataframe", "linalg"):
            self.assertIn(f"--engine {name}={self.root}/engines/libplenty_{name}_v1.so", calls[0])

    def test_default_retains_every_stage_and_failure_propagation(self):
        result = self.run_build("--test")
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertEqual(len(calls), 8)
        self.assertIn("--stage-runtime", calls[3])
        self.assertIn("dataframe", calls[5])
        self.assertIn("linalg", calls[6])
        self.assertTrue(calls[7].startswith("package.sh "))
        for stage in ("build", "check-elf.sh", "test", "engine"):
            with self.subTest(failure=stage):
                self.log.unlink()
                self.env["FAIL_STAGE"] = stage
                result = self.run_build("--test")
                self.assertEqual(result.returncode, 9, result.stderr)
                self.assertFalse(any(c.startswith("package.sh ") for c in self.calls()))

    def test_invalid_combinations_and_wrong_baselines_fail_before_compilation(self):
        for args in (("--phase", "missing"), ("--phase", "engine"),
                     ("--phase", "engine", "--engine", "dataframe linalg"),
                     ("--phase", "engine", "--engine", "unknown"),
                     ("--phase", "prepare", "--engine", "dataframe"),
                     ("--phase", "package"),
                     ("--phase", "package", "--engine-dir", ".", "--test"),
                     ("--phase", "test-run"), ("--phase", "test-run", "--shard", "0/3"),
                     ("--phase", "test-run", "--shard", "4/3"),
                     ("--phase", "test-run", "--shard", "1"),
                     ("--phase", "test-build", "--shard", "1/3"),
                     ("--phase", "prepare", "--test", "--shard", "1/3")):
            with self.subTest(args=args):
                self.assertEqual(self.run_build(*args).returncode, 2)
                self.assertEqual(self.calls(), [])
        for key, value in (("FAKE_GLIBC", "2.39"), ("FAKE_HOST", "x86_64-unknown-linux-gnu")):
            self.env[key] = value
            self.assertNotEqual(self.run_build("--phase", "prepare").returncode, 0)
            self.assertEqual(self.calls(), [])
            del self.env[key]


class LinuxReleaseWorkflow(unittest.TestCase):
    def test_preparations_are_independent_and_packaging_is_a_hard_gate(self):
        workflow = (ROOT / ".github/workflows/archives.yml").read_text()
        for name in ("build", "engine"):
            body = job(workflow, name)
            self.assertIn("needs: plan", body)
            self.assertNotIn("needs: [", body)
            self.assertIn("image: ${{ matrix.image }}", body)
            self.assertIn("options: --user 1001:1001", body)
        self.assertIn("--phase prepare", job(workflow, "build"))
        engine = job(workflow, "engine")
        self.assertIn("!inputs.package_only && '--test'", engine)
        self.assertIn("lint: ${{ inputs.package_only != true }}", engine)
        self.assertIn("target: plenty-${{ matrix.engine }}/target", engine)
        self.assertIn('--phase engine --engine "$ENGINE"', engine)
        package = job(workflow, "package")
        self.assertIn("needs: [plan, build, test-shard, engine]", package)
        condition = " ".join(re.search(r"^    if: >-\n((?: {6}.*\n)+)", package, re.M).group(1).split())
        self.assertEqual(condition, "!cancelled() && needs.plan.outputs.linux == 'true' && "
                         "needs.build.result == 'success' && needs.engine.result == 'success' && "
                         "(inputs.package_only == true || needs.test-shard.result == 'success')")
        self.assertIn("--phase package --engine-dir artifacts/libraries", package)
        self.assertIn("release-linux-compiler-${{ matrix.target }}", package)
        self.assertIn("release-linux-engine-${{ matrix.target }}-*", package)
        self.assertIn("needs: [plan, package]", job(workflow, "smoke"))
        self.assertIn("needs: [plan, scripts, build, test-build, test-shard, engine, package, smoke, native-build, native-engine, native-package, native-smoke]", job(workflow, "timings"))
        self.assertIn("if: always()", job(workflow, "timings"))

    def test_shards_cover_the_suite_in_the_release_container(self):
        workflow = (ROOT / ".github/workflows/archives.yml").read_text()
        build, shard = job(workflow, "test-build"), job(workflow, "test-shard")
        for body in (build, shard):
            self.assertIn("inputs.package_only != true && needs.plan.outputs.linux == 'true'", body)
            self.assertIn("image: ${{ matrix.image }}", body)
            self.assertIn("options: --user 1001:1001", body)
            self.assertIn("CARGO_TARGET_DIR: target/release-tests", body)
            self.assertIn("name: release-linux-tests-${{ matrix.target }}", body)
        self.assertIn("--phase test-build", build)
        self.assertIn("needs: [plan, test-build]", shard)
        self.assertIn("fromJSON(needs.plan.outputs.test_matrix)", shard)
        self.assertIn("SHARD: ${{ matrix.shard }}/${{ matrix.shards }}", shard)
        self.assertIn('--phase test-run --shard "$SHARD"', shard)
        plan = job(workflow, "plan")
        self.assertIn("test_matrix: ${{ steps.pins.outputs.test_matrix }}", plan)

        for select in ("all", "linux", "required"):
            matrices = matrix.matrices(select)
            rows = matrices["test_matrix"]["include"]
            builds = matrices["build_matrix"]["include"]
            self.assertEqual(len(builds), 2)
            for row in builds:
                shards = [r for r in rows if {k: r[k] for k in row} == row]
                self.assertEqual([r["shard"] for r in shards],
                                 list(range(1, shards[0]["shards"] + 1)))
                self.assertEqual({r["shards"] for r in shards}, {len(shards)})
        for select in ("native", "macos"):
            self.assertEqual(matrix.matrices(select)["test_matrix"]["include"], [])

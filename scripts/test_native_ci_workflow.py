"""Guard native job independence, release cache compatibility and qualification gates."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parent.parent


def job(workflow, name):
    return re.search(rf"^  {name}:\n(.*?)(?=^  [a-z][a-z-]*:|\Z)",
                     workflow, re.M | re.S).group(1)


class NativeCiWorkflow(unittest.TestCase):
    def setUp(self):
        self.native = (ROOT / ".github/workflows/portability.yml").read_text()
        self.release = (ROOT / ".github/workflows/archives.yml").read_text()

    def test_portability_only_runs_stable_compiler_matrix(self):
        self.assertNotIn("workflow_dispatch:", self.native)
        self.assertEqual(re.findall(r"^  ([\w-]+):", self.native.split("jobs:\n")[1], re.M),
                         ["compiler"])
        stable = job(self.native, "compiler")
        for target in ("aarch64-apple-darwin", "x86_64-pc-windows-msvc"):
            self.assertIn("target: " + target, stable)
        self.assertIn("rustup toolchain install stable", stable)
        for check in ("native/tools.rs", "native/ring_sources.rs", "platform-tests/Cargo.toml",
                      "cargo build --locked --workspace --timings",
                      "cargo nextest run --locked --workspace --lib", "test_arm_stack_probes::"):
            self.assertIn(check, stable)
        self.assertNotIn("--phase prepare", stable)

    def test_windows_checkouts_match_release_lf_policy_before_hashing(self):
        for workflow, name in ((self.native, "compiler"), (self.release, "native-build"),
                               (self.release, "native-engine"), (self.release, "native-package")):
            body = job(workflow, name)
            self.assertLess(body.index("git config --global core.autocrlf false"),
                            body.index("uses: actions/checkout@"))

    def test_cache_policy_and_valid_cargo_color(self):
        for workflow in (self.native, self.release):
            self.assertIn("\nenv:\n  CARGO_TERM_COLOR: always\n", workflow)
        save = (ROOT / ".github/actions/cargo-target-save/action.yml").read_text()
        self.assertIn("if: github.ref == 'refs/heads/main' &&", save)

    def test_every_restored_build_is_saved_from_the_same_paths(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        uses = re.compile(r"uses: \./\.github/actions/cargo-target-(restore|save)\n((?: {8,}.*\n)+)")
        for workflow in (self.native, self.release, ci):
            found = {"restore": [], "save": []}
            for action, body in uses.findall(workflow):
                paths = re.search(r"^ {10}paths: (.+(?:\n {12}\S+)*)", body, re.M).group(1)
                found[action].append(paths)
            # ci-build restores what the doctests job saves.
            restored = found["restore"] + (["target/ci"] if workflow is ci else [])
            self.assertTrue(found["save"])
            self.assertEqual(sorted(restored), sorted(found["save"]))

    def test_test_shards_always_find_a_ci_build(self):
        body = job((ROOT / ".github/workflows/ci.yml").read_text(), "doctests")
        save = body.index("uses: ./.github/actions/cargo-target-save")
        # With a token, the save would delete the old build before uploading.
        self.assertNotIn("token:", body)
        self.assertLess(save, body.index("- *delete-superseded"))

    def test_ci_tests_with_the_release_rust(self):
        actions = ROOT / ".github/actions"
        self.assertIn(". scripts/release/toolchain.env", (actions / "rust/action.yml").read_text())
        ci_build = (actions / "ci-build/action.yml").read_text()
        self.assertIn("- uses: ./.github/actions/rust\n", ci_build)
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        for text in (ci_build, ci, (ROOT / ".github/workflows/docs.yml").read_text()):
            self.assertNotIn("rustup", text)
        for name in ("test", "doctests", "proxy_tests"):
            self.assertIn("uses: ./.github/actions/ci-build", job(ci, name))
        for name in ("lint", "native-engines"):
            self.assertRegex(job(ci, name), r"actions/rust\n +with:\n +components: rustfmt clippy\n")

    def test_release_scripts_are_tested_on_both_architectures(self):
        body = job(self.release, "scripts")
        self.assertIn("inputs.package_only != true && needs.plan.outputs.linux == 'true'", body)
        self.assertIn("runner: [ubuntu-24.04, ubuntu-24.04-arm]", body)
        self.assertIn("unittest discover -s scripts -p 'test_*.py'", body)

    def test_releases_compile_this_repository_themselves(self):
        for name in ("engine", "native-build", "native-engine"):
            self.assertIn("reuse-workspace: ${{ inputs.package_only != true }}", job(self.release, name))
        self.assertNotIn("paths: target/release-compiler", job(self.release, "build"))

    def test_unified_report_waits_for_native_and_archive_jobs_even_on_failure(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        body = job(ci, "timings")
        self.assertIn("if: always()", body)
        needs = re.search(r"needs: \[(.+)\]", body).group(1).split(", ")
        self.assertIn("portability", needs)
        self.assertIn("archives", needs)
        # Reading the run's timings needs actions: read, which write includes.
        self.assertIn("actions: write", body)
        self.assertIn("- *delete-superseded", body)
        # This job ends before the last jobs save their builds.
        examples = job(ci, "book-example-builds")
        self.assertIn("&delete-superseded", examples)
        self.assertIn("ci_build_cache.py superseded", examples)
        self.assertIn("scripts/check_timings.py ci", body)
        self.assertIn("retention-days: 30", body)

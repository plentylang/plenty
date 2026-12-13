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
                      "cargo test --locked --workspace --lib", "test_arm_stack_probes::"):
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
            # Empty CARGO_TERM_COLOR breaks cargo metadata inside rust-cache.
            self.assertNotRegex(workflow, r'CARGO_TERM_COLOR:\s*[\'\"]{2}')
        self.assertIn("save-if: ${{ github.ref == 'refs/heads/main' }}", job(self.native, "compiler"))

    def test_unified_report_waits_for_native_and_archive_jobs_even_on_failure(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        body = job(ci, "timings")
        self.assertIn("if: always()", body)
        needs = re.search(r"needs: \[(.+)\]", body).group(1).split(", ")
        self.assertIn("portability", needs)
        self.assertIn("archives", needs)
        self.assertIn("actions: read", body)
        self.assertIn("scripts/check_timings.py ci", body)
        self.assertIn("retention-days: 30", body)

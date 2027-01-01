import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import ci_build_cache


class BuildCacheTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name) / "checkout"
        self.target = Path(directory.name) / "target"
        (self.root / "src").mkdir(parents=True)
        for name in ["src/a.rs", "src/b.rs", "Cargo.toml"]:
            (self.root / name).write_text(name)
        # Each test dates a checkout, and a restore that follows it, by hand.
        self.now = self.enterContext(patch.object(ci_build_cache.time, "time_ns"))
        self.git("init", "-q")
        self.git("add", ".")
        self.date_all(1_000)
        ci_build_cache.save(self.root, self.target)

    def git(self, *args):
        subprocess.run(["git", "-C", self.root, *args], check=True, capture_output=True)

    def date_all(self, seconds):
        self.now.return_value = seconds * 10**9
        for name in ["src/a.rs", "src/b.rs", "Cargo.toml", "src", "."]:
            if (self.root / name).exists():
                os.utime(self.root / name, (seconds, seconds))

    def time(self, name):
        return int((self.root / name).stat().st_mtime)

    def test_an_unchanged_checkout_gets_its_times_back(self):
        self.date_all(2_000)
        unchanged, total = ci_build_cache.restore(self.root, self.target)
        self.assertEqual(unchanged, total)
        for name in ["src/a.rs", "src/b.rs", "Cargo.toml", "src", "."]:
            self.assertEqual(self.time(name), 1_000, name)

    def test_a_changed_file_keeps_the_time_of_its_checkout(self):
        (self.root / "src/a.rs").write_text("changed")
        self.date_all(2_000)
        ci_build_cache.restore(self.root, self.target)
        self.assertEqual(self.time("src/a.rs"), 2_000)
        self.assertEqual(self.time("src/b.rs"), 1_000)
        self.assertEqual(self.time("src"), 1_000)

    def test_a_file_changed_back_is_newer_than_the_build_between(self):
        (self.root / "src/a.rs").write_text("changed")
        self.date_all(2_000)
        ci_build_cache.restore(self.root, self.target)
        ci_build_cache.save(self.root, self.target)
        (self.root / "src/a.rs").write_text("src/a.rs")
        self.date_all(3_000)
        ci_build_cache.restore(self.root, self.target)
        self.assertEqual(self.time("src/a.rs"), 3_000)
        self.assertEqual(self.time("src/b.rs"), 1_000)

    def test_a_later_save_keeps_the_first_time_of_a_content(self):
        # Something that the job did not build may be older than this file.
        (self.root / "src/a.rs").write_text("changed")
        self.date_all(2_000)
        ci_build_cache.restore(self.root, self.target)
        ci_build_cache.save(self.root, self.target)
        self.date_all(3_000)
        ci_build_cache.restore(self.root, self.target)
        self.assertEqual(self.time("src/a.rs"), 2_000)

    def test_adding_or_removing_a_file_dates_its_directory(self):
        (self.root / "src/c.rs").write_text("c")
        (self.root / "src/b.rs").unlink()
        self.git("add", "-A")
        self.date_all(2_000)
        ci_build_cache.restore(self.root, self.target)
        self.assertEqual(self.time("src"), 2_000)
        self.assertEqual(self.time("."), 1_000)
        self.assertEqual(self.time("src/a.rs"), 1_000)

    def test_another_targets_times_do_not_leak_into_a_restore(self):
        other = self.target.with_name("other")
        (self.root / "src/a.rs").write_text("changed")
        self.date_all(2_000)
        ci_build_cache.save(self.root, other)
        self.date_all(3_000)
        ci_build_cache.restore(self.root, other)
        self.assertEqual(self.time("src/a.rs"), 2_000)
        ci_build_cache.restore(self.root, self.target)
        self.assertEqual(self.time("src/a.rs"), 3_000)
        self.assertEqual(self.time("src/b.rs"), 1_000)

    def test_without_a_manifest_everything_stays_new(self):
        (self.target / ci_build_cache.MANIFEST).write_text("{")
        self.date_all(2_000)
        self.assertEqual(ci_build_cache.restore(self.root, self.target)[0], 0)
        self.assertEqual(self.time("src/a.rs"), 2_000)

    def test_a_build_is_saved_only_if_something_was_compiled(self):
        unit = self.target / "ci/build/plenty/0123/fingerprint/invoked.timestamp"
        unit.parent.mkdir(parents=True)
        unit.touch()
        os.utime(unit, (1_500, 1_500))
        ci_build_cache.restore(self.root, self.target)
        self.assertFalse(ci_build_cache.compiled(self.target))
        unit.touch()
        self.assertTrue(ci_build_cache.compiled(self.target))

    def test_a_build_without_a_restore_is_saved(self):
        self.assertTrue(ci_build_cache.compiled(self.target))

    def test_slimming_the_cargo_home_keeps_the_dependencies(self):
        home = self.root / "home"
        kept = [
            "git/db/engine-1/pack",
            "git/checkouts/engine-1/abc/.git/HEAD",
            "git/checkouts/engine-1/abc/src/lib.rs",
            "registry/cache/a.crate",
        ]
        dropped = [
            "git/db/suite-2/pack",
            "git/checkouts/engine-1/abc/tests/suite/.git/HEAD",
            "git/checkouts/engine-1/abc/tests/suite/data",
        ]
        for name in kept + dropped:
            (home / name).parent.mkdir(parents=True, exist_ok=True)
            (home / name).touch(mode=0o400)
        removed = ci_build_cache.slim_home(home)
        self.assertEqual(removed, ["suite-2", "tests/suite"])
        for name in kept:
            self.assertTrue((home / name).exists(), name)
        for name in dropped:
            self.assertFalse((home / name).exists(), name)

    def test_only_the_newest_build_of_each_kind_is_kept(self):
        def cache(number, key, ref="refs/heads/main"):
            return {"id": number, "key": key, "ref": ref, "created_at": f"2027-01-0{number}"}

        caches = [
            cache(3, "cargo-ci-Linux-X64-bbbb-commit3"),
            cache(1, "cargo-ci-Linux-X64-aaaa-commit1"),
            cache(2, "cargo-ci-Linux-ARM64-aaaa-commit1"),
            cache(4, "cargo-ci-Linux-X64-bbbb-commit4", ref="refs/heads/other"),
            cache(5, "cargo-home-Linux-aaaa"),
            cache(6, "cargo-home-Linux-bbbb"),
            cache(7, "plenty-fn-Linux-shard-1-aaaa"),
            cache(8, "cargo-release-engine-linalg-Linux-X64-aaaa-commit1"),
            cache(9, "cargo-release-engine-linalg-Linux-X64-aaaa-commit2"),
        ]
        self.assertEqual(ci_build_cache.superseded(caches), [1, 8])

    def test_only_third_party_packages_identify_the_dependencies(self):
        def digest(own, other):
            lockfile = self.root / "Cargo.lock"
            lockfile.write_text(
                f'[[package]]\nname = "plenty"\nversion = "{own}"\n\n'
                f'[[package]]\nname = "libc"\nversion = "{other}"\nsource = "registry"\n'
            )
            return ci_build_cache.dependencies([lockfile])

        self.assertEqual(digest("0.9.20", "1.0.0"), digest("0.9.21", "1.0.0"))
        self.assertNotEqual(digest("0.9.20", "1.0.0"), digest("0.9.20", "1.0.1"))


if __name__ == "__main__":
    unittest.main()

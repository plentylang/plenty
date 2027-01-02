"""Tests for scripts/release: version checks, publication states, and the
consistency of the documented prerequisites with what the smoke test installs.

The archive build and smoke test themselves run through
scripts/release/local-check.sh, which needs Docker; see
book/src/development/releasing.md.
"""

import os
import json
import hashlib
import importlib.util
import re
import shutil
import subprocess
import tempfile
import tomllib
import tarfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
RELEASE = REPO / "scripts" / "release"
INSTALL_PAGE = REPO / "book" / "src" / "design" / "toolchain" / "01-building" / "installing.md"

FAKE_GH = """#!/usr/bin/env bash
echo "gh $*" >> "$FAKE_GH_LOG"
case "$1 $2" in
  "release view")
    if [[ "$*" == *"--json assets"* ]]; then echo "${FAKE_DRAFT_ASSET:-}"; exit; fi
    case "$FAKE_GH_STATE" in
      missing) echo "release not found" >&2; exit 1 ;;
      broken) echo "HTTP 502" >&2; exit 1 ;;
      draft) echo true ;;
      published) echo false ;;
    esac ;;
  "release download") cp "$FAKE_GH_PUBLISHED"/*.sha256 "${@: -1}/" ;;
esac
"""


def run(args, **kwargs):
    return subprocess.run(args, capture_output=True, text=True, **kwargs)


class ThirdPartyNotices(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location(
            "third_party_notices", RELEASE / "third_party_notices.py"
        )
        self.notices = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.notices)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.package = {
            "name": "iced-x86", "version": "1.21.0", "license": "MIT",
            "manifest_path": str(self.root / "Cargo.toml"),
        }

    def test_gpui_component_is_isolated_and_missing_notices_fail_closed(self):
        self.assertEqual(self.notices.COMPONENTS["gpui"], (
            "experiments/packages/gpui/native/Cargo.toml", ("plenty-gpui",)))
        output = self.notices.render([self.package], "gpui")
        self.assertNotIn("SQLite 3.54.0", output)
        self.assertNotIn("vendored reference C codec", output)
        self.package.update(name="missing-gpui-dependency", version="1.0.0", license="MIT")
        with self.assertRaisesRegex(SystemExit, "no license file in shipped packages"):
            self.notices.render([self.package], "gpui")

    def test_source_gui_notices_are_not_release_qualification(self):
        for name in ("iced", "egui"):
            self.assertEqual(self.notices.COMPONENTS[name], (
                f"experiments/packages/{name}/native/Cargo.toml", (f"plenty-{name}",)))
            output = self.notices.render([self.package], name)
            self.assertIn("not a qualified GUI redistribution bundle", output)
            self.assertIn("SQLite 3.54.0", output)  # application archive contains the runtime
            with self.assertRaisesRegex(SystemExit, "no license file"):
                self.notices.render([{**self.package, "name": "unreviewed"}], name)

    def test_omitted_license_uses_complete_pinned_upstream_text(self):
        output = self.notices.render([self.package])
        license_text = (RELEASE / "licenses" / "iced-x86-1.21.0-LICENSE.txt").read_text()
        self.assertIn(license_text.rstrip(), output)
        self.assertIn("Copyright (C) 2018-present iced project and contributors", output)
        self.assertIn("c50f29b7bc305696895c075f3fc7719751426b12/LICENSE.txt", output)

    def test_git_dependency_records_the_resolved_fork_revision(self):
        source = "git+https://example.test/fork?branch=workspace#0123456789abcdef"
        self.package["source"] = source
        self.assertIn(f"Resolved Git source: {source}", self.notices.render([self.package]))

    def test_unreviewed_package_version_or_license_still_fails(self):
        for change in [{"name": "other"}, {"version": "1.22.0"}, {"license": "Apache-2.0"}]:
            with self.subTest(change=change):
                with self.assertRaisesRegex(SystemExit, "no license file in shipped packages"):
                    self.notices.render([{**self.package, **change}])

    def test_packaged_license_takes_precedence(self):
        (self.root / "LICENSE").write_text("Packaged license text")
        output = self.notices.render([self.package])
        self.assertIn("Packaged license text", output)
        self.assertNotIn("License text source:", output)

    def test_missing_bundled_license_fails(self):
        self.notices.LICENSE_DIR = self.root / "missing"
        with self.assertRaises(FileNotFoundError):
            self.notices.render([self.package])

    def test_compiler_notices_include_embedded_std_sources(self):
        output = self.notices.render([self.package])
        for _, license_id, _, source, name in self.notices.EMBEDDED:
            text = (RELEASE / "licenses" / name).read_text().rstrip()
            self.assertIn(text, output)
            self.assertIn(f"License: {license_id}", output)
            self.assertIn(f"Source: {source}", output)
        self.assertIn("Copyright (c) 2014, John MacFarlane", output)
        self.assertIn("UNICODE LICENSE V3", output)
        self.assertIn("Copyright © WHATWG", output)
        self.assertIn("## similar 3.2.1 (std.diff algorithms)", output)
        self.assertIn("Apache License\n                        Version 2.0", output)

    def test_compiler_notices_include_vendored_unicode_normalization(self):
        output = self.notices.render([self.package])
        vendor = REPO / "plenty-runtime/src/unicode/vendor"
        self.assertIn("## unicode-normalization 0.1.25", output)
        self.assertIn("## Unicode Character Database 17.0.0", output)
        for name in ("COPYRIGHT", "LICENSE-APACHE", "LICENSE-MIT"):
            self.assertIn((vendor / name).read_text().rstrip(), output)
        self.assertIn("UNICODE_VERSION: (u8, u8, u8) = (17, 0, 0)", (vendor / "tables.rs").read_text())
        self.assertNotIn("unicode-normalization", self.notices.render([self.package], "dataframe"))

    def test_compiler_notices_include_the_phoenix_client(self):
        output = self.notices.render([self.package])
        assets = REPO / "stdlib/std/actor/webapp/assets"
        self.assertIn("## Phoenix 1.8.19 JavaScript client", output)
        self.assertIn((assets / "phoenix-LICENSE.md").read_text().rstrip(), output)
        # The notice and module name one upstream commit: a changed file needs
        # a new commit in both, and a new digest here.
        digest = hashlib.sha256((assets / "phoenix.min.js").read_bytes()).hexdigest()
        self.assertEqual(digest, "e4e18595e0fef6cccf5ee274ee5b47db7f410d3bdeeeee7600f90b3811206c53")
        commit = "5cf7b8ec0c136204e287a5df77ca2878f9a8556b"
        self.assertIn(commit, output)
        self.assertIn(commit, assets.with_suffix(".plenty").read_text())
        self.assertNotIn("Phoenix", self.notices.render([self.package], "dataframe"))

    def test_every_repository_vendor_directory_has_a_notice(self):
        # Cargo.lock stands in for `cargo metadata`, which this test avoids so
        # it runs without a Rust toolchain; the release build checks the
        # shipped packages themselves.
        lock = tomllib.loads((REPO / "Cargo.lock").read_text())
        packages = [p for p in lock["package"] if "source" in p]
        self.assertEqual(self.notices.uncovered_vendor_dirs(REPO, packages), [])

    def test_uncovered_vendor_directory_fails(self):
        crate = {"name": "covered", "version": "1.0.0"}
        (self.root / "a/vendor/covered-1.0.0").mkdir(parents=True)
        self.assertEqual(self.notices.uncovered_vendor_dirs(self.root, [crate]), [])
        (self.root / "a/vendor/covered-2.0.0").mkdir()
        (self.root / "b/vendor").mkdir(parents=True)
        (self.root / "b/vendor/tables.rs").write_text("")
        (self.root / "plenty-runtime/native/zlib-1.3").mkdir(parents=True)
        (self.root / "target/vendor/build-output").mkdir(parents=True)
        (self.root / "plenty-linalg/vendor/faer").mkdir(parents=True)
        self.assertEqual(
            self.notices.uncovered_vendor_dirs(self.root, [crate]),
            ["a/vendor/covered-2.0.0", "b/vendor", "plenty-runtime/native/zlib-1.3"],
        )
        self.notices.VENDORED_SOURCES = (("", "", "", "", "b/vendor", ()),)
        self.notices.NATIVE_DIRS = ("plenty-runtime/native/zlib-1.3",)
        self.assertEqual(self.notices.uncovered_vendor_dirs(self.root, [crate]),
                         ["a/vendor/covered-2.0.0"])

    def test_missing_embedded_license_fails(self):
        self.notices.LICENSE_DIR = self.root
        (self.root / "iced-x86-1.21.0-LICENSE.txt").write_text("iced")
        with self.assertRaises(FileNotFoundError):
            self.notices.render([self.package])

    def test_direct_vendor_inputs_keep_notices_when_cargo_filters_an_architecture_edge(self):
        vendor = self.root / "plenty-runtime/vendor/cpufeatures-0.3.1"
        vendor.mkdir(parents=True)
        (vendor / "Cargo.toml").write_text('[package]\nname = "cpufeatures"\nversion = "0.3.1"\nlicense = "MIT OR Apache-2.0"\n')
        (vendor / "LICENSE-MIT").write_text("Vendored CPU feature license")
        packages = self.notices.embedded_vendor_packages(self.root, [])
        self.assertEqual([(p["name"], p["version"]) for p in packages], [("cpufeatures", "0.3.1")])
        self.assertIn("Vendored CPU feature license", self.notices.render(packages))

    def test_compiler_bundles_brotli_license_but_dataframe_does_not(self):
        license_text = (REPO / "plenty-runtime/native/brotli-1.2.1/LICENSE").read_text().rstrip()
        compiler = self.notices.render([self.package])
        self.assertIn("## Brotli 1.2.1", compiler)
        self.assertIn(license_text, compiler)
        dataframe = self.notices.render([self.package], "dataframe")
        self.assertNotIn("## Brotli", dataframe)

    def test_dataframe_notices_have_pinned_parquet_licenses_without_sqlite(self):
        nested = self.root / "src/thrift/varint/LICENSE"
        nested.parent.mkdir(parents=True)
        nested.write_text("Nested implementation license")
        package = {**self.package, "name": "polars-parquet-format", "version": "0.1.0", "license": "MIT AND Apache-2.0"}
        output = self.notices.render([package], "dataframe")
        self.assertIn("Copyright (c) 2022 Jorge C Leitao", output)
        self.assertIn("Apache License", output)
        self.assertIn("src/thrift/varint/LICENSE", output)
        self.assertIn("Nested implementation license", output)
        self.assertNotIn("## SQLite", output)
        self.assertNotIn("commonmark.js", output)
        with self.assertRaisesRegex(SystemExit, "no license file"):
            self.notices.render([{**package, "version": "0.2.0"}], "dataframe")


class InstallMold(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.script = self.root / "install-mold.sh"
        shutil.copy(RELEASE / "install-mold.sh", self.script)
        shutil.copy(RELEASE / "target.sh", self.root / "target.sh")
        package = self.root / "mold-test-x86_64-linux"
        (package / "bin").mkdir(parents=True)
        mold = package / "bin" / "mold"
        mold.write_text('#!/bin/sh\necho "mold test"\n')
        mold.chmod(0o755)
        self.archive = self.root / "mold.tar.gz"
        subprocess.run(["tar", "-czf", self.archive, "-C", self.root, package.name], check=True)
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        (self.root / "toolchain.env").write_text(f"MOLD_VERSION=test\nMOLD_SHA256={digest}\n")
        commands = self.root / "commands"
        commands.mkdir()
        curl = commands / "curl"
        curl.write_text('#!/bin/sh\nwhile [ "$1" != -o ]; do shift; done\ncp "$MOLD_TEST_ARCHIVE" "$2"\n')
        curl.chmod(0o755)
        self.env = {**os.environ, "PATH": f"{commands}:{os.environ['PATH']}",
                    "MOLD_TEST_ARCHIVE": str(self.archive), "PLENTY_RELEASE_TARGET": "x86_64-unknown-linux-gnu"}
        self.destination = self.root / "installed linker"

    def test_verified_archive_installs_without_root(self):
        result = run(["bash", self.script, self.destination], env=self.env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("mold test", result.stdout)
        self.assertTrue((self.destination / "bin" / "mold").is_file())

    def test_checksum_failure_never_extracts_or_runs(self):
        self.archive.write_bytes(self.archive.read_bytes() + b"corrupt")
        result = run(["bash", self.script, self.destination], env=self.env)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.destination.exists())
        self.assertNotIn("mold test", result.stdout)

    def test_missing_custom_linker_fails_early(self):
        result = run([REPO / "scripts" / "ci_check_mold.sh"],
                     env={**os.environ, "COMPILER_PATH": str(self.root / "missing")})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("is missing", result.stdout)


class InstallNextest(unittest.TestCase):
    def test_runs_only_a_download_with_the_pinned_digest(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        for name in ("install-nextest.sh", "target.sh"):
            shutil.copy(RELEASE / name, root / name)
        runner = root / "cargo-nextest"
        runner.write_text('#!/bin/sh\necho "nextest test"\n')
        runner.chmod(0o755)
        archive = root / "nextest.tar.gz"
        subprocess.run(["tar", "-czf", archive, "-C", root, runner.name], check=True)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        commands = root / "commands"
        commands.mkdir()
        curl = commands / "curl"
        curl.write_text('#!/bin/sh\nwhile [ "$1" != -o ]; do shift; done\n'
                        f'echo "$3" > "{root}/url"\ncp "{archive}" "$2"\n')
        curl.chmod(0o755)
        for target, pin in (("x86_64-unknown-linux-gnu", "NEXTEST_SHA256"),
                            ("aarch64-unknown-linux-gnu", "NEXTEST_SHA256_AARCH64")):
            env = {**os.environ, "PATH": f"{commands}:{os.environ['PATH']}",
                   "PLENTY_RELEASE_TARGET": target}
            for value, installs in ((digest, True), ("0" * 64, False)):
                with self.subTest(target=target, installs=installs):
                    (root / "toolchain.env").write_text(f"NEXTEST_VERSION=1.2.3\n{pin}={value}\n")
                    destination = root / f"{target} {installs}"
                    result = run(["bash", root / "install-nextest.sh", destination], env=env)
                    self.assertEqual(result.returncode == 0, installs, result.stderr)
                    self.assertEqual("nextest test" in result.stdout, installs)
                    self.assertEqual(destination.exists(), installs)
                    self.assertIn(f"/cargo-nextest-1.2.3/cargo-nextest-1.2.3-{target}.tar.gz",
                                  (root / "url").read_text())


class CheckVersion(unittest.TestCase):
    def script_with_version(self, version):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (root / "scripts" / "release").mkdir(parents=True)
        shutil.copy(RELEASE / "check-version.sh", root / "scripts" / "release")
        (root / "Cargo.toml").write_text(
            f'[package]\nname = "plenty"\nversion = "{version}"\n\n'
            '[dependencies]\nversion = "9.9.9"\n'
        )
        return root / "scripts" / "release" / "check-version.sh"

    def test_release_and_prerelease_tags(self):
        script = self.script_with_version("1.2.3")
        self.assertEqual(run([script, "--print"]).stdout, "1.2.3\n")
        result = run([script, "--tag", "v1.2.3"])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, "version=1.2.3\nprerelease=false\n")
        script = self.script_with_version("1.2.4-rc.1")
        result = run([script, "--tag", "v1.2.4-rc.1"])
        self.assertEqual(result.stdout, "version=1.2.4-rc.1\nprerelease=true\n")

    def test_rejects_mismatched_or_malformed_tags(self):
        script = self.script_with_version("1.2.3")
        for tag in ["v1.2.4", "1.2.3", "v1.2", "v01.2.3", "v1.2.3-", "release"]:
            result = run([script, "--tag", tag])
            self.assertNotEqual(result.returncode, 0, tag)

    def test_writes_github_output(self):
        script = self.script_with_version("0.4.0")
        output = Path(self.enterContext(tempfile.TemporaryDirectory())) / "out"
        run([script, "--tag", "v0.4.0"], env={**os.environ, "GITHUB_OUTPUT": str(output)})
        self.assertEqual(output.read_text(), "version=0.4.0\nprerelease=false\n")


class Publish(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.dist = self.root / "dist"
        stage = self.root / "stage" / "plenty-0.4.0-x86_64-unknown-linux-gnu"
        stage.mkdir(parents=True)
        (stage / "README.md").write_text("# Plenty 0.4.0\n\n## Install\n")
        self.dist.mkdir()
        archive = "plenty-0.4.0-x86_64-unknown-linux-gnu.tar.gz"
        subprocess.run(["tar", "-czf", self.dist / archive, "-C", stage.parent, stage.name], check=True)
        subprocess.run(f"sha256sum {archive} > {archive}.sha256", shell=True, cwd=self.dist, check=True)
        self.checksum = self.dist / f"{archive}.sha256"
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        (bin_dir / "gh").write_text(FAKE_GH)
        (bin_dir / "gh").chmod(0o755)
        self.log = self.root / "gh.log"
        self.env = {
            **os.environ,
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "FAKE_GH_LOG": str(self.log),
            "GITHUB_REPOSITORY": "owner/plenty",
        }

    def publish(self, state, tag="v0.4.0", prerelease="false", published=None):
        self.log.write_text("")
        env = {**self.env, "FAKE_GH_STATE": state, "FAKE_GH_PUBLISHED": str(published or self.dist)}
        result = run([RELEASE / "publish.sh", tag, prerelease, self.dist], env=env)
        calls = [re.sub(r"--notes-file \S+", "--notes-file N", line) for line in self.log.read_text().splitlines()]
        return result, [c.split(" --repo")[0] for c in calls]

    def test_new_release_is_drafted_then_published(self):
        result, calls = self.publish("missing")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, ["gh release view v0.4.0", "gh release create v0.4.0 " + " ".join(
            str(p) for p in sorted(self.dist.iterdir())), "gh release edit v0.4.0"])
        self.assertIn("--draft --verify-tag", self.log.read_text())
        self.assertIn("--draft=false --latest=true", self.log.read_text())

    def test_prerelease_is_not_latest(self):
        result, _ = self.publish("missing", prerelease="true")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("--draft=false --latest=false --prerelease", self.log.read_text())

    def test_interrupted_draft_is_resumed_without_a_second_release(self):
        result, calls = self.publish("draft")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([c.split(" ")[2] for c in calls], ["view", "view", "upload", "edit", "edit"])
        self.assertIn("--clobber", self.log.read_text())

    def test_draft_with_stale_mac_archive_is_not_published(self):
        self.env["FAKE_DRAFT_ASSET"] = "plenty-0.4.0-aarch64-apple-darwin.tar.gz"
        result, calls = self.publish("draft")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unexpected draft asset", result.stderr)
        self.assertEqual(len(calls), 2)

    def test_published_release_is_never_modified(self):
        result, calls = self.publish("published")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([c.split(" ")[2] for c in calls], ["view", "download"])
        other = self.root / "other.sha256"
        other.write_text("0" * 64 + "  plenty-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n")
        published = self.root / "published"
        published.mkdir()
        other.rename(published / self.checksum.name)
        result, calls = self.publish("published", published=published)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([c.split(" ")[2] for c in calls], ["view", "download"])

    def test_incomplete_or_mismatched_assets_never_publish(self):
        result, calls = self.publish("missing", tag="v0.4.1")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, [])
        self.checksum.unlink()
        result, calls = self.publish("missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, [])

    def test_all_target_archives_are_required_and_published_together(self):
        import io
        name = "plenty-0.4.0-aarch64-unknown-linux-gnu"
        archive = self.dist / f"{name}.tar.gz"
        with tarfile.open(archive, "w:gz") as package:
            text = b"# ARM release fixture\n"
            entry = tarfile.TarInfo(f"{name}/README.md")
            entry.size = len(text)
            package.addfile(entry, io.BytesIO(text))
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        archive.with_name(archive.name + ".sha256").write_text(f"{digest}  {archive.name}\n")
        self.env["PLENTY_RELEASE_TARGETS"] = "x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu"
        result, calls = self.publish("missing")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("plenty-0.4.0-aarch64-unknown-linux-gnu.tar.gz", calls[1])
        self.assertIn("plenty-0.4.0-x86_64-unknown-linux-gnu.tar.gz", calls[1])
        (self.dist / "plenty-0.4.0-aarch64-unknown-linux-gnu.tar.gz.sha256").unlink()
        result, calls = self.publish("missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, [])

    def notes(self, targets, version="0.4.0", prerelease="false"):
        env = {**self.env, "PLENTY_RELEASE_TARGETS": targets}
        result = run([RELEASE / "release-notes.sh", version, prerelease], env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_notes_for_manual_only_releases(self):
        for out in (self.notes("aarch64-unknown-linux-gnu"),
                    self.notes("x86_64-unknown-linux-gnu", "0.4.0-rc.1", "true")):
            self.assertNotIn("plenty-manager install", out)
            self.assertIn("README.md", out)
            self.assertIn(".sha256", out)
            self.assertNotIn("Experimental", out)

    def native_archives(self, version="0.4.0"):
        import io
        import zipfile
        for target, ext in [("aarch64-apple-darwin", "tar.gz"), ("x86_64-pc-windows-msvc", "zip")]:
            name = f"plenty-{version}-{target}"
            archive = self.dist / f"{name}.{ext}"
            text = f"# Plenty for {target} (experimental)\n\n## Install\n".encode()
            if ext == "zip":
                with zipfile.ZipFile(archive, "w") as package:
                    package.writestr(f"{name}/README.md", text)
            else:
                with tarfile.open(archive, "w:gz") as package:
                    entry = tarfile.TarInfo(f"{name}/README.md")
                    entry.size = len(text)
                    package.addfile(entry, io.BytesIO(text))
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            archive.with_name(archive.name + ".sha256").write_text(f"{digest}  {archive.name}\n")

    def test_native_os_targets_publish_their_archives(self):
        self.native_archives()
        self.env["PLENTY_RELEASE_TARGETS"] = "x86_64-unknown-linux-gnu aarch64-apple-darwin x86_64-pc-windows-msvc"
        result, calls = self.publish("missing")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("plenty-0.4.0-x86_64-pc-windows-msvc.zip.sha256", calls[1])
        self.assertIn("plenty-0.4.0-aarch64-apple-darwin.tar.gz", calls[1])
        (self.dist / "plenty-0.4.0-x86_64-pc-windows-msvc.zip").unlink()
        result, calls = self.publish("missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, [])

    def test_unlisted_archive_blocks_publication(self):
        self.native_archives()
        result, calls = self.publish("missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unexpected archive/checksum set", result.stderr)
        self.assertEqual(calls, [])

    def test_shortage_notes(self):
        self.env["PLENTY_MACOS_UNAVAILABLE"] = "true"
        notes = self.notes("x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc")
        self.assertIn("macOS unavailable", notes)
        self.assertNotIn("- macOS", notes)
        self.assertIn("- Windows", notes)

    def test_notes_summarize_all_targets_once(self):
        out = self.notes("x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu "
                         "aarch64-apple-darwin x86_64-pc-windows-msvc")
        self.assertEqual(out.count("plenty-manager install 0.4.0"), 1)
        self.assertIn("plenty-manager default 0.4.0", out)
        self.assertIn("ARM64 Linux", out)
        self.assertIn("Experimental", out)
        self.assertIn("\n- macOS", out)
        self.assertIn("\n- Windows", out)
        self.assertEqual(out.count(".sha256"), 1)
        self.assertLess(len(out), 800)

    def test_unknown_lookup_failure_creates_nothing(self):
        result, calls = self.publish("broken")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, ["gh release view v0.4.0"])


class Prerequisites(unittest.TestCase):
    """The archive README, the installation page, and the smoke containers
    must install the same packages."""

    @staticmethod
    def commands(path):
        return [line for line in path.read_text().splitlines() if line.startswith("sudo ")]

    def test_readme_and_book_list_the_same_commands(self):
        readme = self.commands(RELEASE / "README.dist.md")
        self.assertEqual(len(readme), 3)
        self.assertEqual(readme, self.commands(INSTALL_PAGE))

    def test_smoke_containers_install_the_documented_packages(self):
        smoke = (RELEASE / "smoke-in-container.sh").read_text()
        for command in self.commands(RELEASE / "README.dist.md"):
            install = command.split("&&")[-1]
            words = install.split()
            packages = [w for w in words[3:] if not w.startswith("-")]
            manager = words[1]
            line = next(l for l in smoke.splitlines() if f"{manager} " in l and "prerequisites=" in l)
            for package in packages:
                self.assertRegex(line, rf"\s{re.escape(package)}(\s|')", command)

    def test_tested_distributions_are_the_smoke_images(self):
        env = (RELEASE / "toolchain.env").read_text()
        images = re.search(r'SMOKE_IMAGES="([^"]*)"', env).group(1).split()
        names = {"almalinux": "AlmaLinux", "debian": "Debian", "ubuntu": "Ubuntu",
                 "fedora": "Fedora", "archlinux": "Arch Linux"}
        for doc in [RELEASE / "README.dist.md", INSTALL_PAGE]:
            text = " ".join(doc.read_text().split())
            for image in images:
                name, version = re.match(r"([^:]+):([^@]+)", image).groups()
                self.assertIn(names[name], text, doc)
                if version != "latest":
                    self.assertRegex(text, rf"{names[name]} [^.]*{re.escape(version.split('.')[0])}", doc)



class TargetElfAudit(unittest.TestCase):
    """Exercise target identity independently of host binutils support."""
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        readelf = self.root / "readelf"
        readelf.write_text('''#!/bin/sh
case "$1" in
-h) printf "Class: %s\\nData: 2's complement, %s endian\\nMachine: %s\\nType: DYN\\n" "${TEST_CLASS:-ELF64}" "${TEST_ENDIAN:-little}" "${TEST_MACHINE:-AArch64}" ;;
-l) echo "[Requesting program interpreter: ${TEST_LOADER:-/lib/ld-linux-aarch64.so.1}]" ;;
-d) echo '(NEEDED) Shared library: [libc.so.6]' ;;
-V) echo "GLIBC_2.17 GCC_${TEST_GCC:-4.2.0}" ;;
esac
''')
        readelf.chmod(0o755)
        self.env = {**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}",
                    "PLENTY_RELEASE_TARGET": "aarch64-unknown-linux-gnu"}

    def audit(self, **changes):
        return run([RELEASE / "check-elf.sh", "fixture"], env={**self.env, **changes})

    def test_arm_loader_and_machine_are_accepted(self):
        result = self.audit()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_mixed_architecture_loader_word_size_endian_and_gcc_are_rejected(self):
        for changes, message in [({"TEST_MACHINE": "Advanced Micro Devices X86-64"}, "not a aarch64"),
                                 ({"TEST_LOADER": "/lib64/ld-linux-x86-64.so.2"}, "interpreter"),
                                 ({"TEST_CLASS": "ELF32"}, "ELF64"),
                                 ({"TEST_ENDIAN": "big"}, "little-endian"),
                                 ({"TEST_GCC": "4.8.0"}, "newer than GCC_4.2.0")]:
            with self.subTest(changes=changes):
                result = self.audit(**changes)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn(message, result.stderr)


class ReleaseMatrices(unittest.TestCase):
    def test_two_native_targets_and_arm_baseline_current_smokes(self):
        result = run(["python3", "-B", RELEASE / "matrix.py"])
        self.assertEqual(result.returncode, 0, result.stderr)
        values = dict(line.split("=", 1) for line in result.stdout.splitlines())
        builds = json.loads(values["build_matrix"])["include"]
        self.assertEqual({row["runner"] for row in builds}, {"ubuntu-24.04", "ubuntu-24.04-arm"})
        self.assertEqual(len({row["target"] for row in builds}), 2)
        self.assertTrue(all("@sha256:" in row["image"] for row in builds))
        engines = json.loads(values["engine_matrix"])["include"]
        self.assertEqual(len(engines), 4)
        self.assertEqual({(row["target"], row["engine"]) for row in engines},
                         {(row["target"], name) for row in builds for name in ("dataframe", "linalg")})
        for engine in engines:
            self.assertIn({key: engine[key] for key in ("target", "runner", "image")}, builds)
        smokes = json.loads(values["smoke_matrix"])["include"]
        arm = [row for row in smokes if row["target"].startswith("aarch64")]
        self.assertEqual({row["image"].split("@", 1)[0] for row in arm}, {"almalinux:8", "debian:13"})
        self.assertTrue(all(row["runner"] == "ubuntu-24.04-arm" for row in arm))


    def test_native_targets_build_on_their_own_runners(self):
        result = run(["python3", "-B", RELEASE / "matrix.py"])
        values = dict(line.split("=", 1) for line in result.stdout.splitlines())
        native = json.loads(values["native_matrix"])["include"]
        self.assertEqual([(r["target"], r["runner"], r["ext"]) for r in native],
                         [("aarch64-apple-darwin", "macos-15", "tar.gz"),
                          ("x86_64-pc-windows-msvc", "windows-2025", "zip")])
        self.assertEqual(values["targets"].split(), [
            "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu",
            "aarch64-apple-darwin", "x86_64-pc-windows-msvc"])
        self.assertEqual((values["linux"], values["native"]), ("true", "true"))

    def test_dry_run_selection_limits_jobs_and_targets(self):
        for select, linux, native in [("linux", "true", "false"), ("native", "false", "true")]:
            with self.subTest(select=select):
                result = run(["python3", "-B", RELEASE / "matrix.py", "--select", select])
                self.assertEqual(result.returncode, 0, result.stderr)
                values = dict(line.split("=", 1) for line in result.stdout.splitlines())
                self.assertEqual((values["linux"], values["native"]), (linux, native))
                builds = json.loads(values["build_matrix"])["include"]
                rows = json.loads(values["native_matrix"])["include"]
                self.assertEqual(sorted(values["targets"].split()),
                                 sorted([r["target"] for r in builds] + [r["target"] for r in rows]))
                if select == "native":
                    self.assertEqual(json.loads(values["smoke_matrix"])["include"], [])
                    self.assertEqual(json.loads(values["engine_matrix"])["include"], [])
        self.assertNotEqual(run(["python3", "-B", RELEASE / "matrix.py", "--select", "mac"]).returncode, 0)

    def test_workflow_publishes_only_from_tag_pushes(self):
        workflow = (REPO / ".github" / "workflows" / "release.yml").read_text()
        archives = (REPO / ".github/workflows/archives.yml").read_text()
        self.assertIn("tags:", workflow)
        self.assertNotIn("workflow_dispatch:", workflow)
        self.assertIn("package_only: true", workflow)
        self.assertIn("needs: [plan, archives, macos]", workflow)
        self.assertIn("!cancelled() && needs.plan.result == 'success' && needs.archives.result == 'success'", workflow)
        self.assertIn("scripts.release.tag publish", workflow)
        self.assertIn("scripts.release.tag plan", workflow)
        for caller in (workflow, (REPO / ".github/workflows/ci.yml").read_text()):
            self.assertIn("targets: required", caller)
            self.assertIn("targets: macos", caller)
        self.assertIn("needs.plan.outputs.targets", workflow)
        self.assertIn("workflow_dispatch:", archives)
        # Archives of runs whose tests may still fail never match the publish pattern.
        self.assertIn("pattern: release-archive-*", workflow)
        self.assertNotIn("name: release-archive-", archives)
        for name, count in [("${{ inputs.package_only && 'release' || 'candidate' }}-archive-${{ matrix.target }}", 2),
                            ("candidate-archive-${{ matrix.target }}", 2)]:
            self.assertEqual(archives.count(f"          name: {name}\n"), count, name)
        for uses in re.findall(r"uses: (?![.]/)(\S+)", workflow + archives):
            self.assertRegex(uses, r"@[0-9a-f]{40}$", uses)


class ReleasePreparation(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.log = self.root / "calls"
        commands = {
            "ldd": 'echo "ldd (GNU libc) ${FAKE_GLIBC:-2.28}"',
            "rustc": 'if [ "$1" = -vV ]; then echo "host: ${FAKE_HOST:-aarch64-unknown-linux-gnu}"; else echo "rustc pinned"; fi',
            "cc": 'if [ "$1" = -print-prog-name=ld ]; then echo "$FAKE_BIN/ld"; else echo "cc pinned"; fi',
            "ld": 'echo "GNU ld pinned"',
            "rustup": 'echo "rustup $*" >> "$FAKE_LOG"',
            "cargo": 'echo "cargo $*" >> "$FAKE_LOG"; exit 99',
        }
        for name, body in commands.items():
            path = self.bin / name
            path.write_text("#!/usr/bin/env bash\nset -eu\n" + body + "\n")
            path.chmod(0o755)
        self.env = {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}",
                    "PLENTY_RELEASE_TARGET": "aarch64-unknown-linux-gnu",
                    "CARGO_TARGET_DIR": str(self.root / "target"),
                    "CARGO_HOME": str(self.root),
                    "FAKE_BIN": str(self.bin), "FAKE_LOG": str(self.log)}

    def setup(self, **env):
        return run(["bash", RELEASE / "build.sh", "--out-dir", self.root / "dist",
                    "--test", "--phase", "setup"], env={**self.env, **env})

    def test_setup_pins_tools_without_building_or_packaging(self):
        result = self.setup()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.log.read_text().splitlines(), ["rustup component add rustfmt clippy"])
        self.assertEqual(list((self.root / "dist").iterdir()), [])

    def test_setup_still_rejects_wrong_libc_and_host(self):
        for env, message in [({"FAKE_GLIBC": "2.39"}, "release builds need the glibc 2.28 image"),
                             ({"FAKE_HOST": "x86_64-unknown-linux-gnu"}, "differs from host")]:
            with self.subTest(env=env):
                result = self.setup(**env)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
        self.assertFalse(self.log.exists())

    def test_native_packaging_and_publication_require_both_preparations(self):
        workflow = (REPO / ".github/workflows/archives.yml").read_text()
        def job(name):
            return re.search(rf"^  {name}:\n(.*?)(?=^  [a-z][a-z-]*:|\Z)",
                             workflow, re.M | re.S).group(1)
        self.assertIn("needs: plan", job("native-build"))
        self.assertIn("needs: plan", job("native-engine"))
        self.assertNotIn("needs: [", job("native-engine"))
        self.assertIn("!inputs.package_only && '--test'", job("native-build"))
        self.assertIn("!inputs.package_only && '--validate'", job("native-engine"))
        self.assertIn("needs: [plan, native-build, native-engine]", job("native-package"))
        self.assertIn("--phase package --engine-dir", job("native-package"))
        self.assertIn("needs: [plan, native-package]", job("native-smoke"))
        for name in ("scripts", "test-build", "test-shard", "smoke", "native-smoke"):
            self.assertIn("inputs.package_only != true", job(name))
        self.assertIn("smoke-native.py", job("native-smoke"))
        self.assertIn("CARGO_TARGET_DIR: target/release-compiler", job("build"))
        self.assertIn("target: plenty-${{ matrix.engine }}/target", job("engine"))
        self.assertIn("--engine-workspace-targets", job("engine"))


class TargetFacts(unittest.TestCase):
    def facts(self, target):
        script = ('. "$1"; printf "%s|%s|%s|%s|%s|%s" "$release_os" "$release_cpu" "$release_exe" '
                  '"$release_archive_ext" "$release_engines" "$release_experimental"')
        return run(["bash", "-c", script, "facts", RELEASE / "target.sh"],
                   env={**os.environ, "PLENTY_RELEASE_TARGET": target})

    def test_native_os_targets(self):
        expected = {
            "x86_64-unknown-linux-gnu": "linux|x86-64||tar.gz|dataframe linalg|0",
            "aarch64-unknown-linux-gnu": "linux|generic||tar.gz|dataframe linalg|0",
            "aarch64-apple-darwin": "macos|apple-m1||tar.gz|dataframe|1",
            "x86_64-pc-windows-msvc": "windows|x86-64|.exe|zip|dataframe|1",
        }
        for target, facts in expected.items():
            with self.subTest(target=target):
                result = self.facts(target)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, facts)

    def test_unknown_target_fails(self):
        result = self.facts("x86_64-apple-darwin")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsupported release target", result.stderr)

    def test_os_readmes_name_their_archives_and_prerequisites(self):
        for os_name, needles in [("macos", ["macOS 11", "xcode-select --install", "com.apple.quarantine",
                                             "@TARGET@.tar.gz", "experimental"]),
                                 ("windows", ["Windows 10", "Build Tools", "@TARGET@.zip",
                                              "plenty.exe", "experimental"])]:
            text = (RELEASE / f"README.dist-{os_name}.md").read_text()
            for needle in needles:
                self.assertIn(needle, text, os_name)
            self.assertNotIn("glibc", text)


class Archive(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        stage = self.root / "stage"
        self.name = "plenty-0.4.0-x86_64-pc-windows-msvc"
        (stage / self.name / "bin").mkdir(parents=True)
        (stage / self.name / "stdlib" / "std").mkdir(parents=True)
        (stage / self.name / "licenses" / "rust").mkdir(parents=True)
        (stage / self.name / "bin" / "plenty.exe").write_bytes(b"MZ exe")
        (stage / self.name / "stdlib" / "std" / "math.plenty").write_text("pub def id(x: i64) -> i64:\n    x\n")
        (stage / self.name / "README.md").write_text("# Plenty\n")
        (stage / self.name / "licenses" / "rust" / "COPYRIGHT.html").write_text("rust")
        (stage / self.name / "README.md").chmod(0o600)
        (stage / self.name / "bin/dataframe-notices").mkdir()
        (stage / self.name / "bin/dataframe-notices/engine.json").write_text("{}")
        for library in ("plenty_dataframe_v1.dll", "libplenty_dataframe_v1.dylib"):
            (stage / self.name / "bin" / library).write_text("engine")
        self.stage = stage

    def build(self, out, epoch="1700000000"):
        return run(["python3", "-B", RELEASE / "archive.py", self.stage, self.name, out],
                   env={**os.environ, "SOURCE_DATE_EPOCH": epoch})

    def test_archives_are_reproducible_with_fixed_modes(self):
        import zipfile
        for ext in ("zip", "tar.gz"):
            with self.subTest(ext=ext):
                first, second = self.root / f"a.{ext}", self.root / f"b.{ext}"
                self.assertEqual(self.build(first).returncode, 0)
                os.utime(self.stage / self.name / "README.md", (1, 1))
                self.assertEqual(self.build(second).returncode, 0)
                self.assertEqual(first.read_bytes(), second.read_bytes())
                if ext == "zip":
                    with zipfile.ZipFile(first) as archive:
                        modes = {i.filename: (i.external_attr >> 16) & 0o7777 for i in archive.infolist()}
                        names = archive.namelist()
                        self.assertEqual(archive.read(f"{self.name}/README.md"), b"# Plenty\n")
                else:
                    with tarfile.open(first) as archive:
                        members = archive.getmembers()
                        modes = {m.name.rstrip("/") + ("/" if m.isdir() else ""): m.mode for m in members}
                        names = [m.name + ("/" if m.isdir() else "") for m in members]
                        self.assertTrue(all(m.uid == 0 and m.gid == 0 and m.mtime == 1700000000 for m in members))
                self.assertEqual(names, sorted(names))
                self.assertEqual(modes[f"{self.name}/bin/plenty.exe"], 0o755)
                self.assertEqual(modes[f"{self.name}/stdlib/"], 0o755)
                self.assertEqual(modes[f"{self.name}/stdlib/std/"], 0o755)
                self.assertEqual(modes[f"{self.name}/stdlib/std/math.plenty"], 0o444)
                self.assertEqual(modes[f"{self.name}/README.md"], 0o644)
                for entry in ("bin/plenty_dataframe_v1.dll", "bin/libplenty_dataframe_v1.dylib",
                              "bin/dataframe-notices/engine.json"):
                    self.assertEqual(modes[f"{self.name}/{entry}"], 0o644)
                self.assertEqual(modes[f"{self.name}/licenses/"], 0o755)

    def test_unknown_format_fails(self):
        self.assertNotEqual(self.build(self.root / "a.7z").returncode, 0)


class CheckNative(unittest.TestCase):
    """Synthetic Mach-O and PE headers exercise the audit without Apple or
    Microsoft tools."""

    def setUp(self):
        spec = importlib.util.spec_from_file_location("check_native", RELEASE / "check-native.py")
        self.check = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.check)

    @staticmethod
    def macho(dylibs=("/usr/lib/libSystem.B.dylib",), minos=(11, 0), cpu=0x0100000C,
              signed=True, rpath=False, identity=None):
        import struct
        commands = []
        for name in dylibs:
            raw = name.encode() + b"\0"
            raw += b"\0" * (-(24 + len(raw)) % 8)
            commands.append(struct.pack("<IIIIII", 0xC, 24 + len(raw), 24, 2, 0, 0) + raw)
        if identity:
            raw = identity.encode() + b"\0"
            raw += b"\0" * (-(24 + len(raw)) % 8)
            commands.append(struct.pack("<IIIIII", 0xD, 24 + len(raw), 24, 0, 0, 0) + raw)
        if minos:
            commands.append(struct.pack("<IIIIII", 0x32, 24, 1, (minos[0] << 16) | (minos[1] << 8), 0, 0))
        if rpath:
            raw = ("@loader_path" if rpath is True else rpath).encode() + b"\0"
            raw += b"\0" * (-(12 + len(raw)) % 8)
            commands.append(struct.pack("<III", 0x8000001C, 12 + len(raw), 12) + raw)
        if signed:
            commands.append(struct.pack("<IIII", 0x1D, 16, 0, 0))
        body = b"".join(commands)
        return struct.pack("<IiIIIIII", 0xFEEDFACF, cpu, 0, 6 if identity else 2, len(commands), len(body), 0, 0) + body

    @staticmethod
    def pe(dlls=("KERNEL32.dll", "VCRUNTIME140.dll", "api-ms-win-crt-runtime-l1-1-0.dll"),
           machine=0x8664, subsystem=3, dll=False, exports=()):
        import struct
        optional = bytearray(240)
        struct.pack_into("<H", optional, 0, 0x20B)
        struct.pack_into("<H", optional, 68, subsystem)
        struct.pack_into("<I", optional, 108, 16)
        section_rva, raw = 0x1000, 0x400
        table = bytearray(20 * (len(dlls) + 1))
        names = bytearray()
        for i, dependency in enumerate(dlls):
            struct.pack_into("<I", table, 20 * i + 12, section_rva + len(table) + len(names))
            names += dependency.encode() + b"\0"
        if exports:
            export_rva = section_rva + len(table) + len(names)
            export_table = bytearray(40 + 4 * len(exports))
            struct.pack_into("<I", export_table, 24, len(exports))
            struct.pack_into("<I", export_table, 32, export_rva + 40)
            export_names = bytearray()
            for i, symbol in enumerate(exports):
                struct.pack_into("<I", export_table, 40 + 4 * i,
                                 export_rva + len(export_table) + len(export_names))
                export_names += symbol.encode() + b"\0"
            struct.pack_into("<II", optional, 112, export_rva, len(export_table) + len(export_names))
            names += export_table + export_names
        data = bytes(table + names)
        struct.pack_into("<II", optional, 112 + 8, section_rva, len(table))
        coff = struct.pack("<HHIIIHH", machine, 1, 0, 0, 0, len(optional), 0x2022 if dll else 0x22)
        section = struct.pack("<8sIIIIIIHHI", b".idata", len(data), section_rva, len(data), raw, 0, 0, 0, 0, 0)
        header = bytearray(0x40)
        header[:2] = b"MZ"
        struct.pack_into("<I", header, 0x3C, 0x40)
        image = bytes(header) + b"PE\0\0" + coff + bytes(optional) + section
        return image + b"\0" * (raw - len(image)) + data

    def test_macos_baseline_executable_is_accepted(self):
        problems, summary = self.check.check_macho(self.macho(), "11.0")
        self.assertEqual(problems, [])
        self.assertIn("macOS 11.0.0+", summary)
        frameworks = ("/usr/lib/libSystem.B.dylib", "/System/Library/Frameworks/Security.framework/Versions/A/Security")
        self.assertEqual(self.check.check_macho(self.macho(dylibs=frameworks), "11.0")[0], [])

    def test_macos_dylib_identity_and_application_lookup(self):
        library = "libplenty_dataframe_v1.dylib"
        identity = f"@rpath/{library}"
        self.assertEqual(self.check.check_macho(self.macho(identity=identity), "11.0", library=library)[0], [])
        for kwargs in ({"identity": "/build/engine.dylib"}, {"identity": identity, "rpath": True},
                       {"identity": identity, "signed": False}, {"identity": identity, "minos": (15, 0)},
                       {"identity": identity, "cpu": 0x01000007}, {}):
            with self.subTest(kwargs=kwargs):
                self.assertTrue(self.check.check_macho(self.macho(**kwargs), "11.0", library=library)[0])
        app = self.macho(dylibs=(identity,), rpath=True)
        self.assertEqual(self.check.check_macho(app, "11.0", engines=(library,))[0], [])
        self.assertTrue(self.check.check_macho(app, "11.0")[0])
        self.assertTrue(self.check.check_macho(self.macho(dylibs=(identity,)), "11.0", engines=(library,))[0])
        self.assertTrue(self.check.check_macho(self.macho(dylibs=(identity,), rpath="/build/engine"), "11.0", engines=(library,))[0])

    def test_macos_runner_dependencies_are_rejected(self):
        for kwargs, message in [({"dylibs": ("/opt/homebrew/lib/libz.1.dylib",)}, "not a macOS system library"),
                                ({"minos": (15, 0)}, "needs macOS 15.0.0"),
                                ({"minos": None}, "no minimum macOS version"),
                                ({"cpu": 0x01000007}, "expected arm64"),
                                ({"signed": False}, "no code signature"),
                                ({"rpath": True}, "LC_RPATH")]:
            with self.subTest(kwargs=kwargs):
                problems, _ = self.check.check_macho(self.macho(**kwargs), "11.0")
                self.assertTrue(any(message in p for p in problems), problems)
        self.assertIn("fat", self.check.check_macho(b"\xca\xfe\xba\xbe" + b"\0" * 40, "11.0")[0][0])

    def test_windows_system_and_msvc_runtime_imports_are_accepted(self):
        problems, summary = self.check.check_pe(self.pe())
        self.assertEqual(problems, [])
        self.assertIn("VCRUNTIME140.dll", summary)

    def test_windows_exports_are_read_without_native_tools(self):
        symbols = ("pldf_v1_frame", "pldf_v1_collect")
        self.assertEqual(self.check.pe_exports(self.pe(dll=True, exports=symbols)), set(symbols))
        self.assertEqual(self.check.pe_exports(self.pe(dll=True)), set())

    def test_windows_engine_requires_a_dll_and_system_dependencies(self):
        self.assertEqual(self.check.check_pe(self.pe(dll=True, subsystem=2), dll=True)[0], [])
        self.assertIn("expected a DLL", self.check.check_pe(self.pe(), dll=True)[0])
        self.assertIn("expected an executable", self.check.check_pe(self.pe(dll=True))[0])
        self.assertTrue(self.check.check_pe(self.pe(dll=True, dlls=("zlib1.dll",)), dll=True)[0])

    def test_windows_foreign_imports_and_headers_are_rejected(self):
        for kwargs, message in [({"dlls": ("KERNEL32.dll", "libgcc_s_seh-1.dll")}, "imports libgcc_s_seh-1.dll"),
                                ({"dlls": ("zlib1.dll",)}, "imports zlib1.dll"),
                                ({"machine": 0xAA64}, "expected x86-64"),
                                ({"subsystem": 2}, "expected console")]:
            with self.subTest(kwargs=kwargs):
                problems, _ = self.check.check_pe(self.pe(**kwargs))
                self.assertTrue(any(message in p for p in problems), problems)

    def test_linux_executable_is_neither(self):
        elf = b"\x7fELF" + b"\0" * 60
        self.assertTrue(self.check.check_macho(elf, "11.0")[0])
        self.assertTrue(self.check.check_pe(elf)[0])


class SmokeNative(unittest.TestCase):
    """Run smoke-native.py on Linux against a macOS-named archive whose
    executables are shell stand-ins; the real run happens on macos-15."""

    FAKE = r"""#!/bin/sh
case "$1" in
--version) echo "$(basename "$0") 0.4.0 (aarch64-apple-darwin)" ;;
--check) test -f "$2" ;;
--compile)
    if [ "$2" = analysis.plenty ]; then
        library=libplenty_dataframe_v1.dylib
        if [ "$3" = --dist ]; then
            mkdir "$4"
            out="$4/analysis"
            cp -R "$(dirname "$0")/dataframe-notices" "$4/"
        else
            out="$4"
        fi
        cp "$(dirname "$0")/$library" "$(dirname "$out")/"
        printf '#!/bin/sh\ntest -f "$(dirname "$0")/libplenty_dataframe_v1.dylib" || exit 1\nprintf "6\\n"\n' > "$out"
    else
        out="$4"
        printf '#!/bin/sh\nprintf "%%s" "$SMOKE_EXPECTED"\n' > "$out"
    fi
    chmod +x "$out" ;;
analysis.plenty) printf '6\n' ;;
*) printf '%s' "$SMOKE_EXPECTED" ;;
esac
"""

    def setUp(self):
        spec = importlib.util.spec_from_file_location("smoke_native", RELEASE / "smoke-native.py")
        self.smoke = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.smoke)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.name = "plenty-0.4.0-aarch64-apple-darwin"
        stage = self.root / "stage"
        top = stage / self.name
        (top / "bin").mkdir(parents=True)
        (top / "stdlib" / "std").mkdir(parents=True)
        (top / "stdlib" / "std" / "math.plenty").write_text("# fixture std.math\n")
        (top / "lib" / "plenty").mkdir(parents=True)
        for archive in ("libplenty_runtime.a", "libplenty_library_runtime.a",
                        "libplenty_sqlite.a", "libplenty_brotli.a", "libring_core_0_17_14_.a"):
            (top / "lib" / "plenty" / archive).write_text("!<arch>\n")
        (top / "licenses" / "rust").mkdir(parents=True)
        for entry in self.smoke.REQUIRED:
            (top / entry).write_text(entry)
        for tool in ("plenty", "plentyc"):
            (top / "bin" / tool).write_text(self.FAKE)
        notices = top / "bin/dataframe-notices"
        (notices / "licenses/rust").mkdir(parents=True)
        for filename in ("engine.json", "THIRD-PARTY-NOTICES.md", "LICENSE-MIT", "LICENSE-APACHE",
                         "licenses/rust/COPYRIGHT-library.html"):
            (notices / filename).write_text(filename)
        (top / "bin/libplenty_dataframe_v1.dylib").write_text("fixture engine")
        self.stage = stage
        self.archive = self.root / "dist" / f"{self.name}.tar.gz"
        self.archive.parent.mkdir()

    def pack(self, marker=" ", **env):
        subprocess.run(["python3", "-B", RELEASE / "archive.py", self.stage, self.name, self.archive], check=True)
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.archive.with_name(self.archive.name + ".sha256").write_text(f"{digest} {marker}{self.archive.name}\n")
        return run(["python3", "-B", RELEASE / "smoke-native.py", self.archive],
                   env={**os.environ, "SMOKE_EXPECTED": env.get("expected", self.smoke.EXPECTED)})

    def test_relocatable_archive_passes(self):
        result = self.pack()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("PASS plenty-0.4.0-aarch64-apple-darwin", result.stdout)

    def test_signed_engine_rebuild_smoke_accepts_replacement_and_rejects_in_place_copy(self):
        from unittest.mock import patch
        for atomic in (True, False):
            with self.subTest(atomic=atomic), tempfile.TemporaryDirectory(dir=self.root) as temporary:
                root = Path(temporary)
                source = root / "libplenty_dataframe_v1.dylib"
                source.write_bytes(b"original signed bytes")
                app = root / "app"
                app.mkdir()
                output = app / "analysis"
                installed = app / source.name
                installed.write_bytes(source.read_bytes())
                selected_engines = []
                def run(args, env, cwd):
                    if "--force" in args:
                        with Path(args[-1]).open("ab") as signed:
                            signed.write(b"alternate signature")
                    elif "--compile" in args:
                        selected = Path(env["PLENTY_DATAFRAME_ENGINE"])
                        selected_engines.append(selected.name)
                        if atomic:
                            staged = installed.with_suffix(".staged")
                            shutil.copyfile(selected, staged)
                            staged.replace(installed)
                        else:
                            shutil.copyfile(selected, installed)
                    return "6\n" if args == [output] else ""
                with patch.object(self.smoke, "run", run):
                    if atomic:
                        self.smoke.exercise_macos_engine_replacement(root / "plenty", output, root, {}, source)
                        self.assertEqual(len(selected_engines), 2)
                        self.assertEqual(installed.read_bytes(), source.read_bytes())
                    else:
                        with self.assertRaisesRegex(SystemExit, "overwritten in place"):
                            self.smoke.exercise_macos_engine_replacement(root / "plenty", output, root, {}, source)


    def test_binary_mode_checksum_passes(self):
        result = self.pack(marker="*")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("PASS plenty-0.4.0-aarch64-apple-darwin", result.stdout)

    def test_wrong_checksum_filename_and_extra_records_fail(self):
        self.assertEqual(self.pack().returncode, 0)
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        for recorded in (f"{digest} *wrong.zip\n", f"{digest} ?{self.archive.name}\n",
                         f"{digest} **{self.archive.name}\n",
                         f"{digest}  {self.archive.name}\n{digest}  other.zip\n"):
            with self.subTest(recorded=recorded):
                self.archive.with_name(self.archive.name + ".sha256").write_text(recorded)
                result = run(["python3", "-B", RELEASE / "smoke-native.py", self.archive])
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("checksum file does not match", result.stderr)

    def test_wrong_output_missing_file_and_bad_checksum_fail(self):
        result = self.pack(expected="wrong\n")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("printed 'wrong\\n'", result.stderr)
        (self.stage / self.name / "LICENSE-MIT").unlink()
        result = self.pack()
        self.assertIn("missing plenty-0.4.0-aarch64-apple-darwin/LICENSE-MIT", result.stderr)
        self.archive.with_name(self.archive.name + ".sha256").write_text("0" * 64 + f"  {self.archive.name}\n")
        result = run(["python3", "-B", RELEASE / "smoke-native.py", self.archive])
        self.assertIn("checksum file does not match", result.stderr)


if __name__ == "__main__":
    unittest.main()

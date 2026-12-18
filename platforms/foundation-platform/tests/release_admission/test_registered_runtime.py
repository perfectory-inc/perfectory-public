"""Registered jobs run the admitted release's own build output.

No production access: releases, artifacts and the compose project are temporary fixtures laid
out the way the host lays them out (root ADR-0134).
"""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


AREA = Path(__file__).resolve().parents[2]
OPS = AREA / "scripts/ops"
HELPER = "admitted-writer-runtime.sh"
PUBLISHER_IMAGE = "sha256:" + "a" * 64
TIPPECANOE_IMAGE = "sha256:" + "d" * 64


class ReleaseFixture(unittest.TestCase):
    """A host layout: <base>/releases/<sha>, <base>/artifacts/<sha>, <base>/current."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="foundation-runtime-")
        self.addCleanup(self.temp.cleanup)
        self.addCleanup(self.make_writable, Path(self.temp.name))
        self.base = Path(self.temp.name) / "opt/foundation-platform"
        self.release_id = "a" * 40
        self.release = self.install_release(self.release_id)
        (self.base / "current").symlink_to(Path("releases") / self.release_id)
        self.artifacts = self.seal_artifacts(self.release_id, b"#!/bin/sh\nexit 0\n")

    @staticmethod
    def make_writable(path):
        for directory, _, files in os.walk(path):
            os.chmod(directory, 0o755)
            for name in files:
                file = Path(directory) / name
                if not file.is_symlink():
                    file.chmod(0o644)

    def install_release(self, release_id, scripts=(HELPER,)):
        release = self.base / "releases" / release_id
        (release / "scripts/ops").mkdir(parents=True)
        for name in scripts:
            shutil.copyfile(OPS / name, release / "scripts/ops" / name)
            (release / "scripts/ops" / name).chmod(0o555)
        return release

    def seal_artifacts(self, release_id, publisher, manifest_publisher=None):
        artifacts = self.base / "artifacts" / release_id
        (artifacts / "jars").mkdir(parents=True)
        (artifacts / "jars/official.jar").write_bytes(b"frozen dependency")
        binary = artifacts / "foundation-outbox-publisher"
        binary.write_bytes(publisher)
        binary.chmod(0o555)
        files = {
            "foundation-outbox-publisher": manifest_publisher or hashlib.sha256(publisher).hexdigest(),
            "jars/official.jar": hashlib.sha256(b"frozen dependency").hexdigest(),
        }
        (artifacts / "build.json").write_text(json.dumps({"source": release_id, "publisher_image": PUBLISHER_IMAGE, "tippecanoe_image": TIPPECANOE_IMAGE, "files": files}))
        return artifacts

    def source_helper(self, helper, mode="--current", env=None):
        script = 'source "$1" "$2"; printf "%s\\n" "$RELEASE_ROOT" "$PUBLISHER_BIN" "$RELEASE_JARS_DIR" "$SPARK_RELEASE_JARS"'
        return subprocess.run(["bash", "-eu", "-c", script, "test", str(helper), mode],
                              env=env or dict(os.environ), text=True, capture_output=True, check=False)


class AdmittedRuntimeTests(ReleaseFixture):
    """The helper binds a job to <base>/releases/<sha> and <base>/artifacts/<sha>, nothing else."""

    def test_sourcing_without_a_mode_is_refused_rather_than_reading_the_callers_arguments(self):
        # `source file` with no arguments hands it the caller's arguments.
        script = 'set -- complex; source "$0"; printf "%s" "$PUBLISHER_BIN"'
        result = subprocess.run(["bash", "-eu", "-c", script, str(self.base / "current/scripts/ops" / HELPER)],
                                text=True, capture_output=True, check=False)
        self.assertEqual(result.returncode, 65)
        self.assertEqual(result.stdout, "")
        self.assertIn("exactly one of --current or --installed", result.stderr)

    def test_environment_cannot_select_private_source_binary_or_ivy(self):
        env = dict(os.environ, FOUNDATION_MAP_EDIT_FOLD_RELEASE_ROOT="/private/source",
                   FOUNDATION_MAP_EDIT_FOLD_PUBLISHER_BIN="/private/binary",
                   PUBLISHER_BIN="/private/binary", RELEASE_ROOT="/private/source",
                   FOUNDATION_PLATFORM_LAKEHOUSE_IVY_CACHE="/private/ivy")
        result = self.source_helper(self.base / "current/scripts/ops" / HELPER, env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), [
            str(self.release.resolve()), str(self.artifacts.resolve() / "foundation-outbox-publisher"),
            str(self.artifacts.resolve() / "jars"), "/home/spark/.ivy2/official.jar",
        ])

    def test_script_outside_an_installed_release_is_refused(self):
        private = Path(self.temp.name) / "private/scripts/ops" / HELPER
        private.parent.mkdir(parents=True)
        shutil.copyfile(OPS / HELPER, private)
        result = self.source_helper(private)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not inside an installed release", result.stderr)

    def test_installed_release_that_is_not_current_is_refused_unless_asked(self):
        other_id = "b" * 40
        other = self.install_release(other_id)
        self.seal_artifacts(other_id, b"other\n")
        result = self.source_helper(other / "scripts/ops" / HELPER)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("admitted current release", result.stderr)
        # FLOOR's ExecStopPost cleans up with the release it started, after `current` moved.
        result = self.source_helper(other / "scripts/ops" / HELPER, "--installed")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines()[0], str(other.resolve()))

    def test_publisher_with_the_wrong_sha256_is_refused(self):
        binary = self.artifacts / "foundation-outbox-publisher"
        binary.chmod(0o755)
        binary.write_bytes(b"#!/bin/sh\necho substituted\n")
        binary.chmod(0o555)
        result = self.source_helper(self.base / "current/scripts/ops" / HELPER)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("publisher sha256 differs", result.stderr)

    def test_artifacts_of_another_release_are_refused(self):
        manifest = json.loads((self.artifacts / "build.json").read_text())
        manifest["source"] = "b" * 40
        (self.artifacts / "build.json").write_text(json.dumps(manifest))
        result = self.source_helper(self.base / "current/scripts/ops" / HELPER)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("another release", result.stderr)

    def test_tile_bake_runs_the_release_tippecanoe_image(self):
        helper = self.base / "current/scripts/ops" / HELPER
        script = 'source "$1" --current; printf "%s" "$FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_TIPPECANOE_IMAGE"'
        env = dict(os.environ, FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_TIPPECANOE_IMAGE="foundation-tippecanoe:2.79.0-local")
        result = subprocess.run(["bash", "-eu", "-c", script, "test", str(helper)], env=env, text=True, capture_output=True, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, TIPPECANOE_IMAGE)
        # A build that recorded no tippecanoe image (the hand-built tag era) is refused.
        manifest = json.loads((self.artifacts / "build.json").read_text())
        del manifest["tippecanoe_image"]
        (self.artifacts / "build.json").write_text(json.dumps(manifest))
        result = subprocess.run(["bash", "-eu", "-c", script, "test", str(helper)], env=env, text=True, capture_output=True, check=False)
        self.assertEqual(result.returncode, 65)
        self.assertEqual(result.stdout, "")
        self.assertIn("records no tippecanoe image", result.stderr)

    def test_floor_image_other_than_the_release_build_output_is_refused(self):
        helper = self.base / "current/scripts/ops" / HELPER
        bound = self.source_helper(helper, env=dict(os.environ, FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE=PUBLISHER_IMAGE))
        self.assertEqual(bound.returncode, 0, bound.stderr)
        # A pinned, well-formed digest that this release did not build.
        foreign = self.source_helper(helper, env=dict(os.environ,
                                     FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE="sha256:" + "b" * 64))
        self.assertEqual(foreign.returncode, 65)
        self.assertEqual(foreign.stdout, "")
        self.assertIn("not this release's publisher_image", foreign.stderr)

    def test_writable_publisher_is_refused(self):
        (self.artifacts / "foundation-outbox-publisher").chmod(0o755)
        result = self.source_helper(self.base / "current/scripts/ops" / HELPER)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("read-only regular file", result.stderr)


class PublisherBinaryTests(ReleaseFixture):
    """A host job runs the admitted release's publisher, never a binary outside it."""

    def test_no_registered_job_names_a_publisher_outside_its_release(self):
        found = []
        for script in sorted(OPS.glob("*.sh")):
            if script.name == HELPER:
                continue
            text = script.read_text(encoding="utf-8")
            self.assertNotIn("/var/lib/foundation-platform/bin", text, script.name)
            self.assertNotRegex(text, r"PUBLISHER_BIN:-", script.name)
            if "PUBLISHER_BIN" in text or "publisher=" in text:
                self.assertRegex(text, r'source "\$\(dirname "\$\{BASH_SOURCE\[0\]\}"\)/admitted-writer-runtime\.sh"',
                                 script.name)
                found.append(script.name)
            if "spark-submit" in text:
                self.assertIn('--jars "${SPARK_RELEASE_JARS}"', text, script.name)
                self.assertNotIn("--packages", text, script.name)
                self.assertIn('FOUNDATION_PLATFORM_LAKEHOUSE_IVY_CACHE="${RELEASE_JARS_DIR}" '
                              "FOUNDATION_PLATFORM_LAKEHOUSE_IVY_MODE=ro", text, script.name)
        # No host job script runs the publisher since the intelligence document jobs left (2026-12-18).
        self.assertEqual(found, [])


if __name__ == "__main__":
    unittest.main()

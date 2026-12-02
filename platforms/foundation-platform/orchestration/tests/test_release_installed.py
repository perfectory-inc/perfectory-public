"""What a release installed and no longer ships leaves the host (scripts/deploy/release_installed.py, W101c 2026-12-02).

foundation-release.sh installed every unit, admission drop-in and tmpfiles file the release ships and never removed
one a later release stopped shipping: after the jobs that moved to AWS left the job list, their six units stayed in
/etc/systemd/system. In a fake root: the first run (no manifest) takes every file of ours there as installed and
removes what the release does not ship, an operating system unit and a drop-in we did not write stay, a kept unit
(FLOOR's when its config stopped its install) stays, a unit is disabled before its file goes (a template is not), and
a later run removes only what its manifest names.
"""

import json
import pathlib
import sys
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "scripts" / "deploy"))
import release_installed  # noqa: E402

RECORDER = "import sys, pathlib; pathlib.Path(sys.argv[1]).open('a').write(' '.join(sys.argv[2:]) + chr(10))"


def write(path, text="x\n"):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


class AReleasePrunesWhatItNoLongerShips(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        base = pathlib.Path(self.scratch.name)
        self.release, self.root, self.manifest = base / "release", base / "root", base / "state" / "installed.json"
        self.calls = base / "calls.log"
        self.systemctl = [sys.executable, "-c", RECORDER, str(self.calls)]
        for name in ("foundation-a.service", "foundation-a.timer", "foundation-floor.service"):
            write(self.release / "infra/systemd" / name)
        write(self.release / "infra/tmpfiles/foundation-job-state.conf")
        write(self.release / "orchestration/jobs.v1.json", json.dumps(
            {"jobs": [{"id": "a", "systemd_service": "foundation-a.service"}]}))
        units = self.root / "etc/systemd/system"
        for name in ("foundation-a.service", "foundation-a.timer", "foundation-old.service", "foundation-x@.service",
                     "sshd.service"):
            write(units / name)
        write(units / "foundation-a.service.d/10-release-admission.conf")
        write(units / "foundation-old.service.d/10-release-admission.conf")
        write(units / "foundation-x@.service.d/10-release-admission.conf")
        write(units / "foundation-old.service.d/override.conf")
        write(self.root / "etc/tmpfiles.d/foundation-job-state.conf")
        write(self.root / "etc/tmpfiles.d/foundation-old.conf")
        write(self.root / "etc/tmpfiles.d/systemd.conf")

    def tearDown(self):
        self.scratch.cleanup()

    def prune(self, keep=()):
        return release_installed.prune(self.release, self.manifest, list(keep), self.root, self.systemctl)

    def test_the_first_run_removes_every_file_of_ours_the_release_does_not_ship(self):
        removed = self.prune()
        self.assertEqual(removed, ["etc/systemd/system/foundation-old.service",
                                   "etc/systemd/system/foundation-old.service.d/10-release-admission.conf",
                                   "etc/systemd/system/foundation-x@.service",
                                   "etc/systemd/system/foundation-x@.service.d/10-release-admission.conf",
                                   "etc/tmpfiles.d/foundation-old.conf"])
        units = self.root / "etc/systemd/system"
        self.assertTrue((units / "sshd.service").is_file(), "an operating system unit is not ours")
        self.assertTrue((units / "foundation-a.service.d/10-release-admission.conf").is_file())
        self.assertTrue((units / "foundation-old.service.d/override.conf").is_file(), "a drop-in we did not write stays")
        self.assertFalse((units / "foundation-x@.service.d").exists(), "a directory the removal empties goes")
        self.assertTrue((self.root / "etc/tmpfiles.d/systemd.conf").is_file())
        # Disabled before its file goes; a template has no instance to disable.
        self.assertEqual(self.calls.read_text().splitlines(), ["disable --now foundation-old.service"])
        recorded = json.loads(self.manifest.read_text(encoding="utf-8"))["installed"]
        self.assertEqual(recorded, ["etc/systemd/system/foundation-a.service",
                                    "etc/systemd/system/foundation-a.service.d/10-release-admission.conf",
                                    "etc/systemd/system/foundation-a.timer",
                                    "etc/systemd/system/foundation-floor.service",
                                    "etc/systemd/system/foundation-lakehouse-migrate.service.d/10-release-admission.conf",
                                    "etc/tmpfiles.d/foundation-job-state.conf"])

    def test_a_later_run_removes_only_what_its_manifest_names(self):
        self.prune()
        (self.release / "infra/systemd/foundation-a.timer").unlink()
        write(self.root / "etc/systemd/system/foundation-hand.service")
        self.assertEqual(self.prune(), ["etc/systemd/system/foundation-a.timer"])
        self.assertTrue((self.root / "etc/systemd/system/foundation-hand.service").is_file(),
                        "with a manifest, a file the release never installed is not its to remove")

    def test_a_kept_unit_stays_though_the_release_did_not_install_it(self):
        (self.release / "infra/systemd/foundation-floor.service").unlink()
        write(self.root / "etc/systemd/system/foundation-floor.service")
        self.assertNotIn("etc/systemd/system/foundation-floor.service", self.prune(keep=["foundation-floor.service"]))
        self.assertTrue((self.root / "etc/systemd/system/foundation-floor.service").is_file())

    def test_a_manifest_of_another_shape_stops_the_run(self):
        write(self.manifest, json.dumps({"installed": "everything"}))
        with self.assertRaises(ValueError):
            self.prune()


if __name__ == "__main__":
    unittest.main()

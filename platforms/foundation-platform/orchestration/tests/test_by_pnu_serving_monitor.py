"""The hourly serving monitor (scripts/ops/by-pnu-serving-monitor.sh) against a fake publisher.

2026-11-06..07 (incident W21) every Worker deploy rolled back on "the monitor wrote no report":
#1101 made the script point the publisher at its own temporary report, so the report path the
Worker deploy and the rollback rehearsal pass was replaced and the file they read never appeared.
The release layout is the host's (root ADR-0134), as in test_by_pnu_serving_bake.py.
Since root ADR-0637 it also copies the lane's gate sample to R2 for the Worker deploys in CI.
"""

import hashlib
import json
import os
import pathlib
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
OPS = PLATFORM / "scripts/ops"
RELEASE_ID = "f" * 40
PREFIX = "FOUNDATION_PLATFORM_PARCEL_BY_PNU_SERVING"

# Writes a stale-but-passing report, then exits 1 the way the publisher does past the freshness budget.
FAKE_PUBLISHER = r'''#!/usr/bin/env python3
import json, os, sys
with open(os.environ["FOUNDATION_PLATFORM_PARCEL_BY_PNU_SERVING_MONITOR_REPORT_PATH"], "w") as out:
    json.dump({"passed": True, "stale": True, "served_published_at_utc": "2099-10-30T06:49:36Z",
               "served_age_hours": 200.0, "freshness_budget_hours": 48.0}, out)
sys.exit(1)
'''


# Records each aws-cli call the monitor makes through docker; answers the list with FAKE_DOCKER_LISTED.
FAKE_DOCKER = r'''#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
if os.environ.get("FAKE_DOCKER_FAIL"):
    sys.exit(125)
stdin = sys.stdin.read() if "cp" in args else ""
with open(os.path.join(os.environ["FAKE_DOCKER_DIR"], "docker.jsonl"), "a") as log:
    log.write(json.dumps({"args": args, "stdin": stdin,
                          "keys_in_env": bool(os.environ.get("AWS_ACCESS_KEY_ID") and os.environ.get("AWS_SECRET_ACCESS_KEY"))}) + "\n")
if "list-objects-v2" in args:
    print(os.environ["FAKE_DOCKER_LISTED"])
'''


@unittest.skipIf(os.name == "nt", "the release layout needs a POSIX shell")
class ServingMonitorReportTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="by-pnu-monitor-")
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        base = self.root / "opt/foundation-platform"
        release = base / "releases" / RELEASE_ID
        (release / "scripts/ops").mkdir(parents=True)
        for name in ("by-pnu-serving-monitor.sh", "admitted-writer-runtime.sh", "by-pnu-lane-index.sh",
                     "serving_freshness_metrics.py"):
            (release / "scripts/ops" / name).write_bytes((OPS / name).read_bytes())
            (release / "scripts/ops" / name).chmod(0o755)
        (release / "config").mkdir()
        (release / "config/by-pnu-lane-index.v1.json").write_bytes(
            (PLATFORM / "config/by-pnu-lane-index.v1.json").read_bytes())
        (base / "current").symlink_to(pathlib.Path("releases") / RELEASE_ID)
        artifacts = base / "artifacts" / RELEASE_ID
        artifacts.mkdir(parents=True)
        publisher = artifacts / "foundation-outbox-publisher"
        publisher.write_text(FAKE_PUBLISHER)
        publisher.chmod(0o555)
        (artifacts / "build.json").write_text(json.dumps({
            "source": RELEASE_ID, "publisher_image": "sha256:" + "a" * 64, "tippecanoe_image": "sha256:" + "d" * 64,
            "files": {"foundation-outbox-publisher": hashlib.sha256(FAKE_PUBLISHER.encode()).hexdigest(),
                      "jars/fixture.jar": "0" * 64}}))
        self.script = base / "current/scripts/ops/by-pnu-serving-monitor.sh"
        self.metrics = self.root / "metrics"
        self.metrics.mkdir()

    def monitor(self, **env) -> subprocess.CompletedProcess:
        return subprocess.run(["bash", str(self.script), "parcel"], capture_output=True, text=True,
                              env={"PATH": os.environ["PATH"],
                                   "FOUNDATION_BY_PNU_SERVING_MONITOR_METRICS_DIR": str(self.metrics), **env})

    def with_fake_docker(self, listed: str = "None", fail: bool = False) -> dict[str, str]:
        """A `docker` that answers the aws-cli list with `listed` and keeps what `s3 cp -` is given."""
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        docker = bin_dir / "docker"
        docker.write_text(FAKE_DOCKER)
        docker.chmod(0o755)
        sample = self.root / "equality.json"
        sample.write_text(json.dumps({"sample": [{"pnu": "9999910100100010000"}], "documents_compared": 3}))
        return {"PATH": f"{bin_dir}:{os.environ['PATH']}", "FAKE_DOCKER_DIR": str(self.root), "FAKE_DOCKER_LISTED": listed,
                "FAKE_DOCKER_FAIL": "1" if fail else "", f"{PREFIX}_MONITOR_SAMPLE_PATH": str(sample),
                "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID": "fixture-id",
                "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY": "fixture-secret",
                "FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT": "https://r2.invalid",
                "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET": "lakehouse-fixture"}

    def copied(self) -> list[dict]:
        log = self.root / "docker.jsonl"
        return [call for call in map(json.loads, log.read_text().splitlines()) if "cp" in call["args"]] if log.exists() else []

    def test_the_gate_sample_is_copied_to_r2_under_a_new_key_holding_only_the_sample(self):
        result = self.monitor(**self.with_fake_docker())
        self.assertEqual(result.returncode, 1, result.stderr)  # the monitor's own status, unchanged
        [call] = self.copied()
        body = '{"sample":[{"pnu":"9999910100100010000"}]}'
        digest = hashlib.sha256(body.encode()).hexdigest()[:12]
        key = call["args"][-1]
        self.assertRegex(key, rf"^s3://lakehouse-fixture/control/by-pnu-gate-sample/parcel/\d{{8}}T\d{{6}}Z-{digest}\.json$")
        self.assertEqual(call["stdin"], body)
        self.assertTrue(call["keys_in_env"])
        self.assertNotIn("fixture-secret", " ".join(call["args"]))  # by name, never on the command line

    def test_an_unchanged_sample_is_not_written_again(self):
        body = '{"sample":[{"pnu":"9999910100100010000"}]}'
        digest = hashlib.sha256(body.encode()).hexdigest()[:12]
        prefix = "control/by-pnu-gate-sample/parcel/"
        listed = f"{prefix}20991231T000000Z-{'0' * 12}.json\t{prefix}20991231T010000Z-{digest}.json"
        self.monitor(**self.with_fake_docker(listed=listed))
        self.assertEqual(self.copied(), [])

    def test_a_copy_that_fails_does_not_change_the_monitors_status(self):
        result = self.monitor(**self.with_fake_docker(fail=True))
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("gate sample not copied", result.stderr)

    def test_the_callers_report_path_holds_the_report_after_the_monitor_exits(self):
        report = self.root / "caller/report.json"
        report.parent.mkdir()
        result = self.monitor(**{f"{PREFIX}_MONITOR_REPORT_PATH": str(report)})
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertTrue(json.loads(report.read_text(encoding="utf-8"))["passed"])
        self.assertTrue((self.metrics / "by-pnu-serving-parcel.prom").exists())

    def test_without_a_callers_path_the_report_is_temporary_and_still_feeds_the_metrics(self):
        result = self.monitor()
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertTrue((self.metrics / "by-pnu-serving-parcel.prom").exists())


if __name__ == "__main__":
    unittest.main()

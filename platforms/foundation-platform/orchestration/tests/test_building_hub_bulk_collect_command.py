"""The HUB titles job's real command line (scripts/ops/building-hub-bulk-collect.sh, W109g G1(a)).

The script runs from an installed release layout (as in test_registered_factory_command.py). The publisher
is a stand-in that records the settings of the one command it is given, collect-building-hub-bulk, and
answers with a summary and an outcome line. What runs for real is the script: a job no catalog endpoint
names as its own_job asks nothing, a missing variable stops the run before anything reaches hub.go.kr,
and the job's run hands the publisher its job, its run directory, the release's catalog and the live
write, and ends with the publisher's outcome. No docker.
"""

import hashlib
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ORCHESTRATION = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ORCHESTRATION / "dags"))

import job_specs  # noqa: E402

PLATFORM = job_specs.PLATFORM_ROOT
sys.path.insert(0, str(PLATFORM / "scripts/deploy"))
import runtime_secrets  # noqa: E402

JOB = "building_register_titles_collect"
UNIT = "foundation-building-register-titles-collect.service"
SCRIPT = PLATFORM / "scripts/ops/building-hub-bulk-collect.sh"
CATALOG = "docs/catalog/public-source-endpoint-catalog.v1.json"
NEEDS = sorted(runtime_secrets.load().consumer(UNIT).needs)
REQUIRED = sorted(runtime_secrets.script_requirements(SCRIPT))
RELEASE_ID = "e" * 40
HUB = "FOUNDATION_PLATFORM_BUILDING_HUB_BULK"

FAKE_PUBLISHER = r"""#!/usr/bin/env python3
import json, os, sys
hub = "FOUNDATION_PLATFORM_BUILDING_HUB_BULK"
seen = {"argv": sys.argv[1:], **{name[len(hub) + 1:]: value for name, value in os.environ.items()
                                 if name.startswith(hub + "_")}}
with open(os.path.join(os.environ["FAKE_STATE"], "calls.jsonl"), "a", encoding="utf-8") as log:
    log.write(json.dumps(seen) + "\n")
print('building-hub-bulk-collect-json {"job": "%s", "landed": 1}' % os.environ[hub + "_JOB"])
print("foundation-job-outcome " + os.environ.get("FAKE_WORD", "changed"))
"""


class BuildingHubBulkCollectCommand(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="building-hub-bulk-collect-")
        self.addCleanup(self.temp.cleanup)
        root = pathlib.Path(self.temp.name)
        base = root / "opt/foundation-platform"
        release = base / "releases" / RELEASE_ID
        (release / "scripts/ops").mkdir(parents=True)
        for name in ("building-hub-bulk-collect.sh", "admitted-writer-runtime.sh", "job-journal.sh", "database-url.sh"):
            (release / "scripts/ops" / name).write_bytes((PLATFORM / "scripts/ops" / name).read_bytes())
            (release / "scripts/ops" / name).chmod(0o755)
        (release / CATALOG).parent.mkdir(parents=True)
        (release / CATALOG).write_bytes((PLATFORM / CATALOG).read_bytes())
        (base / "current").symlink_to(pathlib.Path("releases") / RELEASE_ID)
        artifacts = base / "artifacts" / RELEASE_ID
        artifacts.mkdir(parents=True)
        publisher = artifacts / "foundation-outbox-publisher"
        publisher.write_text(FAKE_PUBLISHER)
        publisher.chmod(0o555)
        (artifacts / "build.json").write_text(json.dumps({
            "source": RELEASE_ID, "publisher_image": "sha256:" + "a" * 64, "tippecanoe_image": "sha256:" + "d" * 64,
            "files": {"foundation-outbox-publisher": hashlib.sha256(publisher.read_bytes()).hexdigest(),
                      "jars/fixture.jar": "0" * 64}}))
        self.release = release
        self.script = base / "current/scripts/ops/building-hub-bulk-collect.sh"
        self.state = root / "state"
        self.fake = root / "fake"
        self.fake.mkdir()
        self.env = {
            "PATH": os.environ["PATH"], "FOUNDATION_BUILDING_HUB_BULK_COLLECT_STATE_ROOT": str(self.state),
            "FAKE_STATE": str(self.fake), "DATABASE_URL": "postgres://fixture/fixture",
            **{name: "planted-" + name.lower() for name in NEEDS},
            "FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT": "https://r2.invalid",
        }

    def run_job(self, job, env=None):
        return subprocess.run(["bash", str(self.script), job], env=env or self.env, capture_output=True, text=True,
                              timeout=120, check=False)

    def calls(self):
        path = self.fake / "calls.jsonl"
        return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()] if path.exists() else []

    def test_a_job_no_endpoint_names_asks_nothing(self):
        for job in ("", "source_sweep"):
            refused = self.run_job(job)
            self.assertEqual(refused.returncode, 64, refused.stderr)
        self.assertEqual(self.calls(), [])

    def test_a_missing_writer_key_stops_the_run_before_hub_go_kr_is_asked(self):
        env = {name: value for name, value in self.env.items()
               if name != "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID"}
        refused = self.run_job(JOB, env)
        self.assertEqual(refused.returncode, 78, refused.stderr)
        self.assertIn("FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID", refused.stderr)
        self.assertEqual(self.calls(), [])

    def test_the_job_hands_the_publisher_its_job_and_ends_with_its_outcome(self):
        result = self.run_job(JOB)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        self.assertEqual(result.stdout.splitlines()[-1], "foundation-job-outcome changed")
        [seen] = self.calls()
        self.assertEqual(seen["argv"], ["collect-building-hub-bulk"])
        self.assertEqual((seen["JOB"], seen["LIVE_WRITE"], seen["COLLECTION_CONFIRM_FULL_DOWNLOAD"]), (JOB, "1", "1"))
        self.assertEqual(pathlib.Path(seen["ENDPOINT_CATALOG_PATH"]).resolve(), (self.release / CATALOG).resolve())
        self.assertTrue(pathlib.Path(seen["OUTPUT_DIR"]).is_relative_to(self.state / "runs"))
        self.assertIn(f"building-hub-bulk-collect ({JOB}) ok", (self.state / "journal.log").read_text(encoding="utf-8"))
        self.env["FAKE_WORD"] = "unchanged"
        again = self.run_job(JOB)
        self.assertEqual(again.stdout.splitlines()[-1], "foundation-job-outcome unchanged")

    def test_the_unit_supplies_what_the_script_requires(self):
        self.assertLessEqual(set(REQUIRED), set(NEEDS))


class TheJobAndItsEndpoint(unittest.TestCase):
    """The catalog names the job; the job list, the unit and the AWS lane carry the same id."""

    def test_one_endpoint_names_the_job_and_the_lane_writes_its_bronze(self):
        catalog = json.loads((PLATFORM / CATALOG).read_text(encoding="utf-8"))
        owned = [e for e in catalog["endpoints"] if e.get("own_job") == JOB]
        self.assertEqual([e["endpoint_slug"] for e in owned], ["hub-building-building_register_main"])
        self.assertEqual(owned[0]["dataset_slug"], "building_register_main")
        lane = json.loads((PLATFORM / "config/aws-platform.contract.json").read_text(encoding="utf-8"))["collect"]["lanes"][JOB]
        self.assertEqual(lane["environment"]["JOB"], JOB)
        self.assertEqual(lane["write_prefixes"], [f"bronze/source={owned[0]['bronze']['source_slug']}/"])
        self.assertEqual((lane["handover"], lane["state"], lane["env_prefix"]), ("overlap", "ledger", HUB))
        spec = {spec.job_id: spec for spec in job_specs.load_specs()}[JOB]
        self.assertEqual(spec.started_by, "schedule")


if __name__ == "__main__":
    unittest.main()

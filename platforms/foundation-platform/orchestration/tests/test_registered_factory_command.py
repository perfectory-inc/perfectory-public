"""The registered-factory job's real command line (scripts/ops/registered-factory-cycle.sh, root ADR-0280).

The script runs from an installed release layout (as in test_parcel_number_change_collect_command.py).
The publisher is a stand-in: it answers the collect command, the plan command with a plan of
FAKE_OWED zips, and the load command (load-data-go-kr-file-data-silver for the job registered_factory, DuckDB inside the publisher,
root ADR-0559) with a summary line, recording the plans it was given. What runs for real is the
script: a day nothing is owed ends `unchanged` without a load, an owed edition is loaded from the plan
directory and the copies are removed whether the load succeeds or not, and a missing variable stops
the run before anything reaches the portal. No Spark and no docker.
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

UNIT = "foundation-registered-factory.service"
SCRIPT = PLATFORM / "scripts/ops/registered-factory-cycle.sh"
NEEDS = sorted(runtime_secrets.load().consumer(UNIT).needs)
REQUIRED = sorted(runtime_secrets.script_requirements(SCRIPT))
RELEASE_ID = "c" * 40

FAKE_PUBLISHER = r"""#!/usr/bin/env python3
import json, os, sys
state = os.environ["FAKE_STATE"]
with open(os.path.join(state, "calls.log"), "a", encoding="utf-8") as log:
    log.write(sys.argv[1] + "\n")
if sys.argv[1] == "collect-data-go-kr-file-data":
    assert os.environ["FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_DATASETS"] == "registered_factory"
    state = os.environ["FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_STATE_DIR"]
    assert not os.path.exists(os.path.join(state, "accepted.json")), "the pre-ADR-0401 state was moved"
    out = os.environ["FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_OUTPUT_DIR"]
    json.dump({"objects": []}, open(os.path.join(out, "manifest.json"), "w", encoding="utf-8"))
    sys.exit(0)
if sys.argv[1] == "load-data-go-kr-file-data-silver":
    assert os.environ["FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_SILVER_JOB"] == "registered_factory"
    root = os.environ["FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_PLAN_ROOT"]
    plans = sorted(name for name in os.listdir(root) if os.path.isfile(os.path.join(root, name, "plan.json")))
    with open(os.path.join(os.environ["FAKE_STATE"], "load.log"), "a", encoding="utf-8") as log:
        log.write(" ".join(plans) + "\n")
    if os.environ.get("FAKE_LOAD_FAIL") == "1":
        sys.exit(1)
    print('data-go-kr-file-data-summary-json {"status": "loaded"}')
    sys.exit(0)
assert sys.argv[1] == "plan-silver-load-objects", sys.argv
prefix = "FOUNDATION_PLATFORM_SILVER_LOAD_"
assert os.environ[prefix + "TABLE"] == "silver.registered_factory"
assert os.environ[prefix + "SOURCE_SLUGS"] == "datagokr__registered_factory"
assert (os.environ[prefix + "WINDOW_DAYS"], os.environ[prefix + "MAX_OBJECTS"]) == ("7", "1")
out = os.environ[prefix + "OUTPUT_DIR"]
os.makedirs(os.path.join(out, "objects/datagokr__registered_factory"), exist_ok=True)
objects = []
for n in range(int(os.environ["FAKE_OWED"])):
    open(os.path.join(out, "objects/datagokr__registered_factory/x.zip"), "wb").write(b"x")
    objects.append({"object_key": "bronze/source=datagokr__registered_factory/x.zip",
                    "source_slug": "datagokr__registered_factory",
                    "local_path": "objects/datagokr__registered_factory/x.zip", "size_bytes": 1})
late = [o["object_key"] for o in objects] if os.environ.get("FAKE_LATE") == "1" else []
json.dump({"schema_version": "foundation-platform.silver_load_objects.v1", "objects": objects,
           "selection": {"late": late}},
          open(os.path.join(out, "plan.json"), "w", encoding="utf-8"))
"""

FAKE_DOCKER = r"""#!/usr/bin/env python3
import os, sys
open(os.path.join(os.environ["FAKE_STATE"], "docker.log"), "a").write(" ".join(sys.argv[1:]) + "\n")
"""


class RegisteredFactoryCommand(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="registered-factory-")
        self.addCleanup(self.temp.cleanup)
        root = pathlib.Path(self.temp.name)
        base = root / "opt/foundation-platform"
        release = base / "releases" / RELEASE_ID
        (release / "scripts/ops").mkdir(parents=True)
        for name in ("registered-factory-cycle.sh", "admitted-writer-runtime.sh", "job-journal.sh", "database-url.sh",
                     "collector-state-publish.sh"):
            (release / "scripts/ops" / name).write_bytes((PLATFORM / "scripts/ops" / name).read_bytes())
            (release / "scripts/ops" / name).chmod(0o755)
        contracts = release / "infra/lakehouse/contracts"
        contracts.mkdir(parents=True)
        (contracts / "data-go-kr-file-data.contract.json").write_bytes(
            (PLATFORM / "infra/lakehouse/contracts/data-go-kr-file-data.contract.json").read_bytes())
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
        bin_dir = root / "bin"
        bin_dir.mkdir()
        (bin_dir / "docker").write_text(FAKE_DOCKER)
        (bin_dir / "docker").chmod(0o755)
        self.script = base / "current/scripts/ops/registered-factory-cycle.sh"
        self.state = root / "state"
        self.fake = root / "fake"
        self.fake.mkdir()
        self.env = {
            "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}", "FOUNDATION_REGISTERED_FACTORY_STATE_ROOT": str(self.state),
            "FAKE_STATE": str(self.fake), "FAKE_OWED": "0",
            **{name: "planted-" + name.lower() for name in NEEDS},
            "FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT": "https://r2.invalid",
        }

    def run_job(self, step, env=None):
        # W109g split the cycle: `collect` is the job registered_factory_collect, `load` the job registered_factory.
        return subprocess.run(["bash", str(self.script), step], env=env or self.env, capture_output=True, text=True,
                              timeout=120, check=False)

    def test_without_a_step_nothing_runs(self):
        refused = subprocess.run(["bash", str(self.script)], env=self.env, capture_output=True, text=True, timeout=120,
                                 check=False)
        self.assertEqual(refused.returncode, 64, refused.stderr)
        self.assertFalse((self.fake / "calls.log").exists())

    def copies(self):
        return sorted(self.state.rglob("*.zip"))

    def test_nothing_owed_ends_unchanged_without_a_load_and_an_owed_edition_loads_from_its_plan(self):
        collected = self.run_job("collect")
        self.assertEqual(collected.returncode, 0, collected.stderr + collected.stdout)
        self.assertEqual(collected.stdout.splitlines()[-1], "foundation-job-outcome unchanged")
        self.assertEqual([line.split(" ")[0] for line in (self.fake / "calls.log").read_text().splitlines()],
                         ["collect-data-go-kr-file-data"], "the collection plans and loads nothing")
        same = self.run_job("load")
        self.assertEqual(same.returncode, 0, same.stderr + same.stdout)
        self.assertEqual(same.stdout.splitlines()[-1], "foundation-job-outcome unchanged")
        self.assertFalse((self.fake / "load.log").exists(), "no load when the table records every zip")
        self.env["FAKE_OWED"] = "1"
        new = self.run_job("load")
        self.assertEqual(new.returncode, 0, new.stderr + new.stdout)
        self.assertEqual(new.stdout.splitlines()[-1], "foundation-job-outcome changed")
        self.assertEqual((self.fake / "load.log").read_text(encoding="utf-8").splitlines(), ["plan"])
        self.assertFalse((self.fake / "docker.log").exists(), "the load starts no container")
        self.assertEqual(self.copies(), [])

    def test_the_state_from_before_adr_0401_is_moved_once_so_the_landed_edition_is_not_fetched_again(self):
        old = self.state / "collector/accepted.json"
        old.parent.mkdir(parents=True)
        old.write_text('{"attach_file_id": "FILE_000000000000001"}')
        result = self.run_job("collect")
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        moved = self.state / "collector/registered_factory/accepted.json"
        self.assertEqual(json.loads(moved.read_text())["attach_file_id"], "FILE_000000000000001")
        self.assertFalse(old.exists())

    def test_a_late_edition_is_loaded_and_fails_the_run(self):
        self.env.update(FAKE_OWED="1", FAKE_LATE="1")
        result = self.run_job("load")
        self.assertNotEqual(result.returncode, 0)
        self.assertTrue((self.fake / "load.log").exists(), "the late edition is loaded")
        self.assertIn("LATE", (self.state / "journal.log").read_text(encoding="utf-8"))
        self.assertNotIn("foundation-job-outcome", result.stdout)

    def test_a_failed_load_removes_its_copy_and_leaves_nothing_to_hand_on(self):
        # The zip has no commit record, so the next run's plan fetches it again from R2.
        self.env.update(FAKE_OWED="1", FAKE_LOAD_FAIL="1")
        failed = self.run_job("load")
        self.assertNotEqual(failed.returncode, 0)
        self.assertEqual(self.copies(), [])
        self.assertFalse((self.state / "lakehouse/pending").exists())

    def test_every_registered_job_of_this_script_ends_with_one_outcome_line(self):
        # Root ADR-0260: a run without the line is failed. W109g split the cycle into `collect` and `load`; W101c moved
        # the collection to its AWS-only job, so the host registers only `load`, read from its unit, and its run ends
        # with the line exactly once. The `collect` branch stays for the root switch PR-B and is run by the tests above.
        programs = {}
        for spec in job_specs.load_specs():
            unit = job_specs.service_unit_text(spec.systemd_service)
            for line in unit.splitlines():
                if line.startswith("ExecStart=") and "/scripts/ops/registered-factory-cycle.sh " in line:
                    programs[spec.job_id] = line.split("registered-factory-cycle.sh ", 1)[1].split()
        self.assertEqual(sorted(programs.values()), [["load"]])
        for job_id, args in programs.items():
            with self.subTest(job_id):
                result = self.run_job(*args)
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
                lines = [line for line in result.stdout.splitlines() if line.startswith("foundation-job-outcome ")]
                self.assertEqual(len(lines), 1, result.stdout)
                self.assertEqual(result.stdout.splitlines()[-1], lines[0])

    def test_a_missing_variable_stops_the_run_before_anything_reaches_the_portal(self):
        self.assertLessEqual(set(REQUIRED), set(NEEDS))
        for name in REQUIRED:
            with self.subTest(name):
                env = dict(self.env)
                del env[name]
                result = self.run_job("collect", env)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(name, result.stderr)
                self.assertFalse((self.fake / "calls.log").exists())
                self.assertFalse(self.state.exists(), "no state was written")


if __name__ == "__main__":
    unittest.main()

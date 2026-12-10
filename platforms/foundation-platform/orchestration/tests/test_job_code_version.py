"""A job's code version (orchestration/dags/job_code_version.py, root ADR-0499), inferred from the tree.

2026-11-10/11: data_go_kr_file_data, the zoning bake and the real transaction Gold failed, their fixes
deployed hours later, and each waited for its next daily slot. The reconciler starts such a job once
when a release changes its code version, so the version must move with the files the run executes and
stay put for everything else. A synthetic tree pins the inference rules; the real tree pins that the
three jobs reach the files their fixes changed.
"""

import json
import pathlib
import sys
import tempfile
import unittest

ORCHESTRATION = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ORCHESTRATION / "dags"))

import job_code_version  # noqa: E402

TREE = {
    "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n',
    "crates/tool/Cargo.toml": '[package]\nname = "foundation-tool"\n\n[dependencies]\nlib = { path = "../lib" }\n',
    "crates/tool/src/main.rs": "fn main() {}\n",
    "crates/tool/src/tests.rs": "#[test] fn t() {}\n",
    "crates/lib/Cargo.toml": '[package]\nname = "foundation-lib"\n',
    "crates/lib/src/lib.rs": "pub fn f() {}\n",
    "crates/other/Cargo.toml": '[package]\nname = "foundation-other"\n',
    "crates/other/src/main.rs": "fn main() {}\n",
    "infra/systemd/foundation-a.service": "[Service]\nExecStart=/opt/foundation-platform/current/scripts/ops/a.sh\n",
    "infra/systemd/foundation-lane@.service": "[Service]\nExecStart=/opt/foundation-platform/current/scripts/ops/lane.sh %i\n",
    "scripts/ops/a.sh": (
        '#!/usr/bin/env bash\n'
        'source "$(dirname "${BASH_SOURCE[0]}")/common.sh"\n'
        '# scripts/ops/b.sh does the other half (a comment, not code)\n'
        '"${PUBLISHER_BIN}" plan  # foundation-other is named only here, in a comment\n'
        'spark /workspace/infra/lakehouse/spark/jobs/a_job.py --contract '
        '"${RELEASE_ROOT}/infra/lakehouse/contracts/a.contract.json"\n'
        'exec foundation-tool run\n'),
    "scripts/ops/common.sh": "PUBLISHER_BIN=/opt/foundation-platform/artifacts/foundation-tool\n",
    "scripts/ops/b.sh": "echo b\n",
    "scripts/ops/lane.sh": 'echo "$1"\n',
    "infra/lakehouse/spark/jobs/a_job.py": (
        '"""Reads like b_job.py does (a docstring, not code)."""\n'
        'import helper\n'
        'SETTINGS = "x.settings.json"\n'),
    "infra/lakehouse/spark/jobs/helper.py": "VALUE = 1\n",
    "infra/lakehouse/spark/jobs/b_job.py": "VALUE = 2\n",
    "config/x.settings.json": "{}\n",
    "infra/lakehouse/contracts/a.contract.json": json.dumps({"purpose": "scripts/ops/b.sh writes the rest"}),
    "infra/lakehouse/contracts/lanes.contract.json": json.dumps({"lanes": {"east": {"rows": 1}}}),
    "infra/lakehouse/contracts/other.contract.json": json.dumps({"lanes": {"west": {}}}),
    "docs/a.md": "scripts/ops/a.sh\n",
}
A = {"id": "a", "systemd_service": "foundation-a.service"}
EAST = {"id": "east", "systemd_service": "foundation-lane@east.service"}


class Inference(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="job-code-version-")
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        for relative, text in TREE.items():
            (self.root / relative).parent.mkdir(parents=True, exist_ok=True)
            (self.root / relative).write_text(text, encoding="utf-8")
        self.clear()

    def clear(self):
        for cached in (job_code_version._tree, job_code_version._crates, job_code_version._reached,
                       job_code_version._digest, job_code_version._contract_strings, job_code_version._lane_digest,
                       job_code_version._without_row_neutral):
            cached.cache_clear()

    def edit(self, relative, text):
        (self.root / relative).write_text(text, encoding="utf-8")
        self.clear()

    def test_a_job_reaches_its_unit_what_its_code_names_and_its_binarys_crates(self):
        self.assertEqual(job_code_version.files(A, self.root), sorted([
            "infra/systemd/foundation-a.service", "scripts/ops/a.sh", "scripts/ops/common.sh",
            "infra/lakehouse/spark/jobs/a_job.py", "infra/lakehouse/spark/jobs/helper.py", "config/x.settings.json",
            "infra/lakehouse/contracts/a.contract.json",
            "crates/tool/Cargo.toml", "crates/tool/src/main.rs", "crates/lib/Cargo.toml", "crates/lib/src/lib.rs",
        ]))

    def test_the_version_moves_with_a_reached_file_and_with_nothing_else(self):
        before = job_code_version.version(A, self.root)
        for relative in ("scripts/ops/b.sh", "infra/lakehouse/spark/jobs/b_job.py", "crates/tool/src/tests.rs",
                         "crates/other/src/main.rs", "docs/a.md"):
            with self.subTest(unreached=relative):
                self.edit(relative, "changed\n")
                self.assertEqual(job_code_version.version(A, self.root), before)
        for relative in ("infra/lakehouse/spark/jobs/helper.py", "crates/lib/src/lib.rs", "config/x.settings.json"):
            with self.subTest(reached=relative):
                self.edit(relative, f"changed {relative}\n")
                self.assertNotEqual(job_code_version.version(A, self.root), before)
                before = job_code_version.version(A, self.root)

    def test_a_lanes_version_moves_with_its_files_and_their_imports_and_not_with_what_they_name(self):
        # Root ADR-0635 (coordinator 2026-12-03): a release that changes only the pairing rules (or a module they
        # import) starts the AWS pairing lane, as the host re-paired on the rules' digest; a release that changes only
        # what the rules name (the platform contract, the job list) or the binary does not start it.
        rules = ["infra/lakehouse/spark/jobs/a_job.py"]
        self.assertIsNone(job_code_version.lane_version([], self.root))
        before = job_code_version.lane_version(rules, self.root)
        for relative in ("config/x.settings.json", "infra/lakehouse/spark/jobs/b_job.py", "crates/lib/src/lib.rs",
                         "crates/tool/src/main.rs"):
            with self.subTest(unchanged_by=relative):
                self.edit(relative, "changed\n")
                self.assertEqual(job_code_version.lane_version(rules, self.root), before)
        for relative in ("infra/lakehouse/spark/jobs/helper.py", "infra/lakehouse/spark/jobs/a_job.py"):
            with self.subTest(changed_by=relative):
                self.edit(relative, f"changed {relative}\n")
                self.assertNotEqual(job_code_version.lane_version(rules, self.root), before)
                before = job_code_version.lane_version(rules, self.root)

    def test_a_lanes_contract_counts_without_its_row_neutral_fields(self):
        # Coordinator 2026-12-10 (root ADR-0646): a gold-versions lane lists the contracts its build reads (the
        # place link's method list), and an edit that cannot change a row (root ADR-0647, #2163: a description, a
        # reason, a gate's number) re-runs no lane; an edit to what the build reads does.
        spark = ORCHESTRATION.parent / "infra" / "lakehouse" / "spark" / "jobs" / "gold_code_version.py"
        (self.root / "infra/lakehouse/spark/jobs").mkdir(parents=True, exist_ok=True)
        self.edit("infra/lakehouse/spark/jobs/gold_code_version.py", spark.read_text(encoding="utf-8"))
        self.edit("infra/lakehouse/contracts/gold-panel-rebuild.contract.json", json.dumps({"code_version": {
            "row_neutral": {"reason": "r", "keys": {"$comment": "c", "description": "d"},
                            "fields": {"methods.contract.json": {"gate.max_share": "g"}}}}}))
        methods = "infra/lakehouse/contracts/methods.contract.json"

        def contract(comment="why", description="what", share=0.1, version=1):
            return json.dumps({"$comment": comment, "gate": {"max_share": share},
                               "lines": [{"method": "source_pnu", "version": version, "description": description}]})

        self.edit(methods, contract())
        before = job_code_version.lane_version([methods], self.root)
        for neutral in (contract(comment="other"), contract(description="other"), contract(share=0.2)):
            with self.subTest(neutral=neutral):
                self.edit(methods, neutral)
                self.assertEqual(job_code_version.lane_version([methods], self.root), before)
        self.edit(methods, contract(version=2))
        self.assertNotEqual(job_code_version.lane_version([methods], self.root), before)

    def test_a_slice_counts_the_shared_files_and_its_own_entry_alone(self):
        # Coordinator 2026-12-10 (root ADR-0646): a lane cut into slices gives each slice the version of the shared
        # files and its own entry of the list, so a source added to the list, or another source changed, re-runs no
        # other slice; a change to its own entry or to a shared file does.
        (self.root / "infra/lakehouse/spark/jobs").mkdir(parents=True, exist_ok=True)
        spark = ORCHESTRATION.parent / "infra" / "lakehouse" / "spark" / "jobs" / "gold_code_version.py"
        self.edit("infra/lakehouse/spark/jobs/gold_code_version.py", spark.read_text(encoding="utf-8"))
        self.edit("infra/lakehouse/contracts/gold-panel-rebuild.contract.json",
                  json.dumps({"code_version": {"row_neutral": {"reason": "r", "keys": {"$comment": "c"}}}}))
        methods = "infra/lakehouse/contracts/methods.contract.json"
        one, two = {"source": "a", "table": "silver.a"}, {"source": "b", "table": "silver.b"}

        def version(entries, entry, lines=1):
            self.edit(methods, json.dumps({"lines": [{"method": "m", "version": lines}], "sources": entries}))
            return job_code_version.lane_version([methods], self.root, (methods, "sources", entry))

        before = version([one], one)
        self.assertEqual(version([one, two], one), before)
        self.assertEqual(version([one, {**two, "table": "silver.c"}], one), before)
        self.assertNotEqual(version([{**one, "table": "silver.c"}], {**one, "table": "silver.c"}), before)
        self.assertNotEqual(version([one], one, lines=2), before)
        self.assertNotEqual(version([one, two], two), before)
        with self.assertRaises(ValueError):
            job_code_version.lane_version([methods], self.root, ("other.json", "sources", one))

    def test_a_template_instance_reaches_the_contracts_that_name_it(self):
        reached = job_code_version.files(EAST, self.root)
        self.assertIn("infra/lakehouse/contracts/lanes.contract.json", reached)
        self.assertNotIn("infra/lakehouse/contracts/other.contract.json", reached)
        self.assertEqual(job_code_version.unit_files(EAST, self.root), ["infra/systemd/foundation-lane@.service"])

    def test_a_services_open_files_drop_in_is_its_jobs_code_instance_or_not(self):
        # 2026-11-23: the 실거래 versions build failed 11 runs at systemd's 1024 open files; the limit its job
        # now states is rendered into <service>.d/50-open-files.conf, and a change to it is a change to the job.
        for job, service, unit in ((A, "foundation-a.service", "foundation-a.service"),
                                   (EAST, "foundation-lane@east.service", "foundation-lane@.service")):
            with self.subTest(service=service):
                before = job_code_version.version(job, self.root)
                dropin = f"infra/systemd/{service}.d/50-open-files.conf"
                (self.root / dropin).parent.mkdir(parents=True)
                self.edit(dropin, "[Service]\nLimitNOFILE=65536\n")
                self.assertEqual(job_code_version.unit_files(job, self.root), [f"infra/systemd/{unit}", dropin])
                self.assertNotEqual(job_code_version.version(job, self.root), before)


class TheRealTree(unittest.TestCase):
    """Each job reaches the file its 2026-11-10/11 fix changed, and not another job's script."""

    def files(self, job_id):
        return set(job_code_version.files(job_code_version.job_of(job_id)))

    def test_the_three_jobs_reach_what_their_fixes_changed(self):
        cases = {
            "data_go_kr_file_data": "scripts/ops/data-go-kr-file-data-cycle.sh",  # #1230 fixed its Spark job; the load is the publisher's now
            "gold_parcel_real_transaction_rebuild": "infra/lakehouse/spark/jobs/real_transaction_silver_to_gold.py",  # #1262
            "zoning_tile_bake": "scripts/ops/zoning-tile-bake.sh",  # #1234
        }
        for job_id, fixed in cases.items():
            with self.subTest(job_id):
                self.assertIn(fixed, self.files(job_id))
        self.assertNotIn("scripts/ops/zoning-tile-bake.sh", self.files("data_go_kr_file_data"))
        self.assertFalse({path for path in self.files("data_go_kr_file_data") if path.startswith("docs/")})

    def test_each_gold_versions_lane_digests_the_stage_its_commits_record(self):
        # Coordinator 2026-12-10: a release that changes a gold-versions build re-runs that lane alone. Each lane
        # lists the stage whose code_version() its commits record, so the two versions move together; two lanes
        # with different stages have different versions.
        platform = json.loads((job_code_version.PLATFORM / "config" / "aws-platform.contract.json")
                              .read_text(encoding="utf-8"))
        lanes = {job_id: lane for job_id, lane in platform["collect"]["lanes"].items()
                 if lane["command"] == "run-gold-versions"}
        self.assertTrue(lanes)
        versions = {}
        for job_id, lane in lanes.items():
            with self.subTest(lane=job_id):
                stage = lane.get("platform_files", {}).get("STAGE_SOURCE")
                self.assertIsNotNone(stage, f"{job_id} lists no STAGE_SOURCE")
                self.assertIn("fn code_version", (job_code_version.PLATFORM / stage).read_text(encoding="utf-8"))
                versions[job_id] = job_code_version.lane_version(sorted(lane["platform_files"].values()))
                self.assertRegex(versions[job_id], r"^[0-9a-f]{64}$")
        self.assertNotEqual(versions["gold_place_link_versions_build"], versions["gold_place_id_versions_build"])

    def test_the_command_line_prints_the_version_and_the_files(self):
        import contextlib
        import io

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(job_code_version.main(["data_go_kr_file_data"]), 0)
        self.assertRegex(out.getvalue().strip(), r"^[0-9a-f]{64}$")
        self.assertEqual(job_code_version.main(["no_such_job"]), 64)


if __name__ == "__main__":
    unittest.main()

"""What a release changes and which jobs write it (scripts/deploy/release_changes.py, root ADR-0270 deploy D3)."""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = PLATFORM / "scripts/deploy/release_changes.py"

CONTRACTS = {"silver.a": {"columns": [{"name": "k"}]}, "silver.b": {"columns": [{"name": "k"}]}}
GRAPH = {
    "nodes": [{"id": "src"}, {"id": "a", "table_name": "silver.a"}, {"id": "b", "table_name": "silver.b"}],
    "edges": [{"id": "src-to-a", "from": "src", "to": "a"}, {"id": "src-to-b", "from": "src", "to": "b"}],
}
STEPS = {"state_directory": "/var/lib/perfectory/deploy-steps", "steps": {"lakehouse-migrate": {
    "inputs": ["infra/lakehouse/contracts", "infra/lakehouse/spark/jobs"],
    "per_table": {"infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json": "contracts"}}}}
JOBS = {"jobs": [{"id": "write_a", "pipeline_graph_edges": ["src-to-a"]},
                 {"id": "write_b", "pipeline_graph_edges": ["src-to-b"]},
                 {"id": "maintenance", "pipeline_graph_edges": []}]}


class ReleaseChanges(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="release-changes-")
        self.addCleanup(temp.cleanup)
        self.running, self.new = pathlib.Path(temp.name) / "running", pathlib.Path(temp.name) / "new"
        for root in (self.running, self.new):
            self.write(root, "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json", {"contracts": CONTRACTS})
            self.write(root, "orchestration/jobs.v1.json", JOBS)
            self.write(root, "docs/catalog/pipeline-graph.v1.json", GRAPH)
            self.write(root, "config/deploy-steps.contract.json", STEPS)
            self.write(root, "infra/lakehouse/spark/jobs/migrate.py", "program")
            (root / "migrations").mkdir()
            (root / "migrations/0001_first.sql").write_text("select 1;\n")

    @staticmethod
    def write(root, relative, value):
        (root / relative).parent.mkdir(parents=True, exist_ok=True)
        (root / relative).write_text(json.dumps(value), encoding="utf-8")

    def run_script(self, running=None, new=None):
        result = subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), str(running or self.running), str(new or self.new)],
                                capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout.splitlines()

    def test_a_changed_table_names_the_jobs_that_write_it_and_those_the_graph_cannot_place(self):
        changed = {**CONTRACTS, "silver.a": {"columns": [{"name": "k"}, {"name": "added"}]}}
        self.write(self.new, "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json", {"contracts": changed})
        self.assertEqual(self.run_script(), [
            "lakehouse tables this release changes: silver.a",
            "postgres migrations this release adds: none",
            "jobs that write them: write_a",
            "jobs whose writes the pipeline graph does not name: maintenance",
            "jobs the deploy holds until the release is live: maintenance, write_a",
        ])

    def test_an_added_or_removed_table_is_a_change(self):
        self.write(self.new, "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json",
                   {"contracts": {"silver.a": CONTRACTS["silver.a"], "silver.c": {"columns": []}}})
        self.assertEqual(self.run_script()[0], "lakehouse tables this release changes: silver.b, silver.c")

    def test_a_postgres_migration_makes_every_job_a_writer(self):
        (self.new / "migrations/0002_second.sql").write_text("select 2;\n")
        self.assertEqual(self.run_script(), [
            "lakehouse tables this release changes: none",
            "postgres migrations this release adds: 0002_second.sql",
            "jobs that write them (a postgres migration: every job): write_a, write_b",
            "jobs whose writes the pipeline graph does not name: maintenance",
            "jobs the deploy holds until the release is live: every job",
        ])

    def test_a_release_that_changes_nothing_names_no_job(self):
        self.assertEqual(self.run_script(), ["lakehouse tables this release changes: none",
                                             "postgres migrations this release adds: none",
                                             "jobs the deploy holds until the release is live: none"])

    def test_the_real_tree_reads(self):
        # The committed inputs have the shape this reads: the release against itself changes nothing. (The copy says
        # nothing of a retiring host, which would hold no job before reading anything:
        # test_a_retiring_host_holds_nothing.)
        copy = self.new
        shutil.rmtree(copy)
        steps = json.loads((PLATFORM / "config/deploy-steps.contract.json").read_text(encoding="utf-8"))
        for relative in ("orchestration/jobs.v1.json", "docs/catalog/pipeline-graph.v1.json",
                         "config/deploy-steps.contract.json", "migrations",
                         *steps["steps"]["lakehouse-migrate"]["inputs"]):
            (copy / relative).parent.mkdir(parents=True, exist_ok=True)
            (shutil.copytree if (PLATFORM / relative).is_dir() else shutil.copy)(PLATFORM / relative, copy / relative)
        steps.pop("host_retiring", None)
        (copy / "config/deploy-steps.contract.json").write_text(json.dumps(steps), encoding="utf-8")
        self.assertEqual(self.run_script(PLATFORM, copy), ["lakehouse tables this release changes: none",
                                                            "postgres migrations this release adds: none",
                                                            "jobs the deploy holds until the release is live: none"])
        contracts = json.loads((copy / "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json").read_text(encoding="utf-8"))
        contracts["contracts"]["silver.building_register_floor"]["columns"].append(
            {"name": "added", "logical_type": "string", "required": False})
        (copy / "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json").write_text(json.dumps(contracts))
        lines = self.run_script(PLATFORM, copy)
        self.assertEqual(lines[0], "lakehouse tables this release changes: silver.building_register_floor")
        self.assertIn("building_register_floor", lines[2].split(": ", 1)[1].split(", "))

    def test_a_retiring_host_holds_nothing(self):
        # 2026-12-16: the data host's scheduler container stopped, so a deploy that paused a DAG stopped at step 0 and
        # never handed the host to the release that shuts it down. A retiring release holds no job, a migration or not.
        self.write(self.new, "config/deploy-steps.contract.json", {**STEPS, "host_retiring": True})
        (self.new / "migrations/0002_second.sql").write_text("select 2;\n")
        hold = self.running.parent / "hold"
        subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), str(self.running), str(self.new), "--hold-file", str(hold)],
                       check=True, capture_output=True, timeout=30)
        self.assertEqual(hold.read_text(encoding="utf-8"), "")
        self.assertEqual(self.run_script(), ["jobs the deploy holds until the release is live: none (the host is retiring)"])

    def test_a_job_whose_orchestrator_changes_is_held(self):
        # Root ADR-0583 §6: the deploy that switches a group pauses its Airflow DAGs at step 0 and starts its
        # sensors at step 7; a release that changes no table held nothing, and both could decide the job.
        jobs = json.loads(json.dumps(JOBS))
        switched = next(job for job in jobs["jobs"] if job["id"] == "write_a")
        switched.update(enabled=True, dagster_stage="dagster")
        self.write(self.new, "orchestration/jobs.v1.json", jobs)
        self.assertEqual(self.run_script(), ["lakehouse tables this release changes: none",
                                             "postgres migrations this release adds: none",
                                             "jobs whose orchestrator this release changes: write_a",
                                             "jobs the deploy holds until the release is live: write_a"])

    def test_the_hold_file_names_the_held_jobs_one_per_line_or_every_job(self):
        hold = self.running.parent / "hold"

        def held():
            subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), str(self.running), str(self.new),
                            "--hold-file", str(hold)], check=True, capture_output=True, timeout=30)
            return hold.read_text(encoding="utf-8")

        self.assertEqual(held(), "", "nothing changes: nothing is held")
        changed = {**CONTRACTS, "silver.b": {"columns": []}}
        self.write(self.new, "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json", {"contracts": changed})
        self.assertEqual(held(), "maintenance\nwrite_b\n")
        (self.new / "migrations/0002_second.sql").write_text("select 2;\n")
        self.assertEqual(held(), "*\n", "a postgres migration holds every job")

    # Root ADR-0308 review (2026-10-29): the hold read one file of the migration's inputs, so a change
    # to its program or a backfill ran the migration over tables whose writers were not held.

    def test_any_other_input_of_the_migration_holds_the_writers_of_every_table(self):
        (self.new / "infra/lakehouse/spark/jobs/migrate.py").write_text("changed")
        lines = self.run_script()
        self.assertTrue(lines[0].startswith("lakehouse tables this release changes: every table (2): "
                                            "infra/lakehouse/spark/jobs/migrate.py changed"), lines[0])
        self.assertEqual(lines[-1], "jobs the deploy holds until the release is live: maintenance, write_a, write_b")

    def test_a_job_that_writes_no_table_is_held_by_the_tables_its_asset_is_made_from(self):
        # Root ADR-0333 §5: a by-PNU bake's asset is a lane's packs, made from one Gold. Before, the
        # graph placed it nowhere and every table change held it: 2026-10-28 a release that changed no
        # table the public-auction bake reads held it paused, and it missed its Gold's event 3912.
        # The reconciler reads metadata and writes nothing: nothing a release changes holds it.
        graph = {"nodes": [*GRAPH["nodes"], {"id": "packs-a"}, {"id": "packs-b"}],
                 "edges": [*GRAPH["edges"], {"id": "a-to-packs", "from": "a", "to": "packs-a"},
                           {"id": "b-to-packs", "from": "b", "to": "packs-b"}]}
        jobs = {"jobs": [*JOBS["jobs"], {"id": "bake_a", "pipeline_graph_edges": ["a-to-packs"]},
                         {"id": "bake_b", "pipeline_graph_edges": ["b-to-packs"]},
                         {"id": "reconcile", "pipeline_graph_edges": [], "reconciles": ["bake_a", "bake_b"]}]}
        for root in (self.running, self.new):
            self.write(root, "docs/catalog/pipeline-graph.v1.json", graph)
            self.write(root, "orchestration/jobs.v1.json", jobs)
        changed = {**CONTRACTS, "silver.a": {"columns": [{"name": "k"}, {"name": "added"}]}}
        self.write(self.new, "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json", {"contracts": changed})
        self.assertEqual(self.run_script()[2:], [
            "jobs that write them: bake_a, write_a",
            "jobs whose writes the pipeline graph does not name: maintenance",
            "jobs the deploy holds until the release is live: bake_a, maintenance, write_a",
        ])

    def test_a_job_that_lands_bronze_only_is_not_held_by_a_table_change(self):
        # Root ADR-0557. 2026-11-12 04:19Z a release that changed silver.real_estate_broker_member
        # drained the daily source sweep 29 minutes in: its edges reach only source groups (Bronze
        # objects and their ledger), so the graph placed it nowhere and every table change held it.
        # Its RAON step (eight files, about 2.3 h) never ran. A Postgres migration still holds it.
        graph = {"nodes": [{"id": "sweep"}, {"id": "src", "type": "source_group"}, *GRAPH["nodes"][1:]],
                 "edges": [*GRAPH["edges"], {"id": "sweep-to-src", "from": "sweep", "to": "src"}]}
        jobs = {"jobs": [*JOBS["jobs"], {"id": "sweep", "pipeline_graph_edges": ["sweep-to-src"]}]}
        for root in (self.running, self.new):
            self.write(root, "docs/catalog/pipeline-graph.v1.json", graph)
            self.write(root, "orchestration/jobs.v1.json", jobs)
        changed = {**CONTRACTS, "silver.a": {"columns": [{"name": "k"}, {"name": "added"}]}}
        self.write(self.new, "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json", {"contracts": changed})
        self.assertEqual(self.run_script()[2:], [
            "jobs that write them: write_a",
            "jobs whose writes the pipeline graph does not name: maintenance",
            "jobs the deploy holds until the release is live: maintenance, write_a",
        ])
        (self.new / "migrations/0002_second.sql").write_text("select 2;\n")
        lines = self.run_script()
        self.assertIn("sweep", lines[3])
        self.assertEqual(lines[4], "jobs the deploy holds until the release is live: every job")

    def test_a_new_input_file_is_a_change_and_a_readme_is_not(self):
        (self.new / "infra/lakehouse/contracts/README.md").write_text("prose")
        self.assertEqual(self.run_script()[0], "lakehouse tables this release changes: none")
        self.write(self.new, "infra/lakehouse/contracts/lakehouse-known-drift.json", {"tables": []})
        self.assertIn("every table", self.run_script()[0])

    def host_run(self, host):
        result = subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), str(self.running), str(self.new), "--host"],
                                env={**os.environ, "FOUNDATION_DEPLOY_STEPS_HOST_ROOT": str(host)},
                                capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout.splitlines()

    def test_on_the_host_the_running_release_is_the_baseline_only_once_it_was_migrated_here(self):
        host = self.running.parent / "host"
        (host / "var/lib/perfectory").mkdir(parents=True)
        (host / "var/lib/perfectory").chmod(0o755)
        lines = self.host_run(host)
        self.assertIn("every table (2): the running release is not what this host last migrated", lines[0])
        subprocess.run([sys.executable, "-I", "-B", str(SCRIPT.parent / "deploy_steps.py"), "ran", str(self.running),
                        "lakehouse-migrate"], env={**os.environ, "FOUNDATION_DEPLOY_STEPS_HOST_ROOT": str(host)},
                       check=True, timeout=30)
        self.assertEqual(self.host_run(host)[0], "lakehouse tables this release changes: none")

    def test_on_the_host_the_migrations_plan_over_a_fresh_ledger_names_the_tables(self):
        # W83b: 2026-11-13 deploy 4014f933 changed lakehouse-engine.contract.json, held every table (140),
        # paused 92 DAGs and stopped three running jobs; the migration had nothing to do to them.
        host = self.running.parent / "host"
        (host / "var/lib/perfectory").mkdir(parents=True)
        (host / "var/lib/perfectory").chmod(0o755)
        subprocess.run([sys.executable, "-I", "-B", str(SCRIPT.parent / "deploy_steps.py"), "ran", str(self.running),
                        "lakehouse-migrate"], env={**os.environ, "FOUNDATION_DEPLOY_STEPS_HOST_ROOT": str(host)},
                       check=True, timeout=30)
        steps = json.loads(json.dumps(STEPS))
        steps["steps"]["lakehouse-migrate"]["closure"] = {"program": "migrate", "directories": [
            "infra/lakehouse/spark/jobs", "infra/lakehouse/contracts"], "backfills": "BACKFILLS"}
        steps["steps"]["lakehouse-migrate"]["reverify"] = {"production_shape": "/var/lib/shape/ledger.json"}
        steps["steps"]["lakehouse-migrate"]["inputs"].append("scripts/ops/lakehouse-migrate.sh")
        plan = "def ledger_plan(shapes):\n    return {name: 'add' for name in shapes if name == 'silver.b'}\n"
        for root in (self.running, self.new):
            self.write(root, "config/deploy-steps.contract.json", steps)
            (root / "infra/lakehouse/spark/jobs/migrate.py").write_text(plan, encoding="utf-8")
            (root / "scripts/ops").mkdir(parents=True, exist_ok=True)
        # The migration's runner changed: by its inputs alone, every table.
        (self.running / "scripts/ops/lakehouse-migrate.sh").write_text("old", encoding="utf-8")
        (self.new / "scripts/ops/lakehouse-migrate.sh").write_text("new", encoding="utf-8")
        now = __import__("datetime").datetime.now(__import__("datetime").timezone.utc)
        self.write(host, "var/lib/shape/ledger.json",
                   {"captured_at": now.strftime("%Y-%m-%dT%H:%M:%SZ"), "tables": {"silver.a": {}, "silver.b": {}}})
        lines = self.host_run(host)
        self.assertIn("lakehouse tables this release changes: silver.b", lines)
        self.assertIn("jobs the deploy holds until the release is live: maintenance, write_b", lines)
        # An old ledger cannot answer: every table, as before.
        old = now - __import__("datetime").timedelta(hours=25)
        self.write(host, "var/lib/shape/ledger.json",
                   {"captured_at": old.strftime("%Y-%m-%dT%H:%M:%SZ"), "tables": {"silver.a": {}, "silver.b": {}}})
        lines = self.host_run(host)
        self.assertTrue(any(line.startswith("lakehouse tables this release changes: every table") for line in lines),
                        lines)

    def test_two_trees_are_its_arguments(self):
        result = subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), str(self.new)], capture_output=True, text=True)
        self.assertEqual(result.returncode, 64)


ANALYZER = PLATFORM / "infra/lakehouse/spark/jobs/gold_code_version.py"
PROGRAM = """import shared


BACKFILLS = {("silver.a", "k"): ("builds", "k_column")}


def main():
    return shared.plan()


if __name__ == "__main__":
    main()
"""
SHARED = '''DRIFT = "known-drift.json"


def plan():
    return DRIFT
'''
BUILDS = """def k_column():
    return 1


def unrelated():
    return 2
"""


class ReleaseChangesByClosure(unittest.TestCase):
    """Root ADR-0437: a file of the migration's directories holds the writers only of what the
    migration's own code reaches. 2026-11-06 nine of fourteen deploys held every job for a new source
    contract or another job's script, and each stopped the parcel Gold rebuild two hours in."""

    write = staticmethod(ReleaseChanges.write)
    run_script = ReleaseChanges.run_script

    def setUp(self):
        ReleaseChanges.setUp(self)
        steps = json.loads(json.dumps(STEPS))
        steps["steps"]["lakehouse-migrate"]["closure"] = {
            "program": "migrate", "directories": ["infra/lakehouse/spark/jobs", "infra/lakehouse/contracts"],
            "backfills": "BACKFILLS"}
        for root in (self.running, self.new):
            self.write(root, "config/deploy-steps.contract.json", steps)
            jobs = root / "infra/lakehouse/spark/jobs"
            for name, text in (("migrate", PROGRAM), ("shared", SHARED), ("builds", BUILDS), ("other_job", "X = 1")):
                (jobs / f"{name}.py").write_text(text, encoding="utf-8")
            shutil.copy(ANALYZER, jobs / ANALYZER.name)
            self.write(root, "infra/lakehouse/contracts/known-drift.json", {"tables": {}})

    def test_another_jobs_script_or_a_contract_the_migration_never_names_holds_nothing(self):
        (self.new / "infra/lakehouse/spark/jobs/other_job.py").write_text("X = 2", encoding="utf-8")
        self.write(self.new, "infra/lakehouse/contracts/new-source-objects.json", {"source": "new"})
        (self.new / "infra/lakehouse/spark/jobs/builds.py").write_text(BUILDS.replace("return 2", "return 3"),
                                                                       encoding="utf-8")
        self.assertEqual(self.run_script()[0], "lakehouse tables this release changes: none")

    def test_the_programs_code_or_a_contract_it_names_holds_every_table(self):
        (self.new / "infra/lakehouse/spark/jobs/shared.py").write_text(SHARED.replace("return DRIFT", "return 0"),
                                                                       encoding="utf-8")
        line = self.run_script()[0]
        self.assertTrue(line.startswith("lakehouse tables this release changes: every table (2): "), line)
        self.assertIn("infra/lakehouse/spark/jobs/shared.py::plan", line)
        (self.new / "infra/lakehouse/spark/jobs/shared.py").write_text(SHARED, encoding="utf-8")
        self.write(self.new, "infra/lakehouse/contracts/known-drift.json", {"tables": {"silver.a": {}}})
        self.assertIn("every table", self.run_script()[0])

    def test_a_backfills_function_holds_the_writers_of_its_table(self):
        (self.new / "infra/lakehouse/spark/jobs/builds.py").write_text(BUILDS.replace("return 1", "return 4"),
                                                                       encoding="utf-8")
        self.assertEqual(self.run_script()[-1], "jobs the deploy holds until the release is live: maintenance, write_a")


if __name__ == "__main__":
    unittest.main()

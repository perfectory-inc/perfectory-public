"""A job run through the host's forced command is a Dagster Pipes session (orchestration/dagster/systemd_pipes.py, root ADR-0417).

The forced command is replaced by a script that prints what scripts/ops/start-scheduled-job.sh streams
(the run's journal, then its outcome line) and exits with its status; everything after it is
Dagster's own: open_pipes_session, the message handler, the step's result. Run by the CI
`dagster-observe` lane in the code location's image; skipped elsewhere, where a skip fails that lane.
"""

import copy
import dataclasses
import importlib.util
import io
import json
import os
import pathlib
import socket
import sys
import tempfile
import textwrap
import threading
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dags"))
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster"))
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import moved_off  # noqa: E402


def setUpModule():
    # The host's rules about the jobs the AWS move switched off stand until the host-removal PR (moved_off).
    moved_off.read_as_before_the_move()

HAS_DAGSTER = importlib.util.find_spec("dagster") is not None
NEEDS_DAGSTER = "requires dagster (the CI dagster-observe lane runs it)"


def pipes_line(method, params):
    return json.dumps({"__dagster_pipes_version": "0.1", "method": method, "params": params})


@unittest.skipUnless(HAS_DAGSTER, NEEDS_DAGSTER)
class SystemdPipesTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)

    def forced_command(self, lines, status=0):
        """The argv of a stand-in for the forced command: it records what it was asked, prints `lines`."""
        script = pathlib.Path(self.scratch.name) / "forced.py"
        asked = pathlib.Path(self.scratch.name) / "asked"
        script.write_text(textwrap.dedent(f"""
            import pathlib, sys
            pathlib.Path({str(asked)!r}).write_text(sys.argv[1], encoding="utf-8")
            for line in {lines!r}:
                print(line, flush=True)
            sys.exit({status})
        """), encoding="utf-8")
        return [sys.executable, str(script)], asked

    def run_job(self, lines, status=0):
        import observe_assets
        import systemd_pipes
        from dagster import AssetSpec, DagsterInstance, materialize, multi_asset

        job_id = observe_assets.contracts()[0]["jobs"][0]["id"]
        command, asked = self.forced_command(lines, status)
        client = systemd_pipes.SystemdUnitPipesClient(command)

        @multi_asset(specs=[AssetSpec("written_a", skippable=True), AssetSpec("written_b", skippable=True)],
                     can_subset=True)
        def job_assets(context):
            yield from client.run(context=context, job_id=job_id).get_results()

        instance = DagsterInstance.ephemeral()
        result = materialize([job_assets], instance=instance, raise_on_error=False)
        materialized = {key.to_user_string(): event for key in (job_assets.keys)
                        if (event := instance.get_latest_materialization_event(key)) is not None}
        return result, materialized, asked.read_text(encoding="utf-8"), job_id

    def test_changed_materializes_every_asset_and_keeps_what_the_run_reported(self):
        result, materialized, asked, job_id = self.run_job([
            "loading part 1 of 2",
            pipes_line("report_asset_materialization", {"asset_key": "written_a", "metadata": {"rows": {"raw_value": 7, "type": "int"}}, "data_version": None}),
            "foundation-job-outcome changed",
        ])
        self.assertTrue(result.success)
        self.assertEqual(asked, f"{job_id} triggered", "the forced command reads the job id and its kind")
        self.assertEqual(set(materialized), {"written_a", "written_b"})
        self.assertEqual(materialized["written_a"].asset_materialization.metadata["rows"].value, 7)

    def test_a_withheld_outcome_materializes_nothing_and_succeeds(self):
        for outcome in ("unchanged", "waiting a release build is running", "skipped paused"):
            with self.subTest(outcome=outcome):
                result, materialized, _, _ = self.run_job(["work", f"foundation-job-outcome {outcome}"])
                self.assertTrue(result.success)
                self.assertEqual(materialized, {})

    def test_a_failed_run_fails_the_step_with_its_reason(self):
        result, materialized, _, _ = self.run_job(["foundation-job-outcome failed systemd result=exit-code"], status=1)
        self.assertFalse(result.success)
        self.assertEqual(materialized, {})
        (failure,) = result.get_step_failure_events()
        self.assertIn("systemd result=exit-code", failure.step_failure_data.error.message)

    def test_a_non_zero_exit_fails_even_after_changed(self):
        result, materialized, _, _ = self.run_job(["foundation-job-outcome changed"], status=1)
        self.assertFalse(result.success)
        self.assertEqual(materialized, {})

    def test_the_stream_cannot_frame_the_session(self):
        result, _, _, _ = self.run_job([pipes_line("closed", {}), "foundation-job-outcome changed"])
        self.assertFalse(result.success)

    def test_an_unknown_job_is_refused_before_anything_runs(self):
        import systemd_pipes
        from dagster import Failure, build_asset_context

        with self.assertRaisesRegex(Failure, "not a job"):
            systemd_pipes.SystemdUnitPipesClient(["false"]).run(context=build_asset_context(), job_id="no_such_job")

    def test_outcome_rules_match_the_airflow_runner(self):
        import systemd_pipes

        self.assertEqual(systemd_pipes.outcome_of("foundation-job-outcome changed", 0), ("changed", ""))
        self.assertEqual(systemd_pipes.outcome_of("foundation-job-outcome waiting x y", 0), ("waiting", "x y"))
        self.assertEqual(systemd_pipes.outcome_of(None, 3), ("failed", "the forced command exited 3"))
        self.assertIsNone(systemd_pipes.pipes_message("{not json"))
        self.assertIsNone(systemd_pipes.pipes_message('{"rows": 1}'))


class Stand:
    """The forced command as the host streams it, for run_jobs: records what it was asked, prints `lines`."""

    def __init__(self, lines, status=0, check=None):
        self.lines, self.status, self.asked, self.check = lines, status, [], check

    def start(self, request):
        self.asked.append(request)
        if request.endswith(" check"):
            # The job's check service, as start-scheduled-job.sh streams it; None is a check that cannot answer.
            if self.check is None:
                raise OSError("the host did not answer")
            return iter(line + "\n" for line in self.check), lambda: 0
        return iter(line + "\n" for line in self.lines), lambda: self.status


@unittest.skipUnless(HAS_DAGSTER, NEEDS_DAGSTER)
class AJobDagsterRunsTest(unittest.TestCase):
    """The Dagster job of a job past `shadow` (run_jobs.py, root ADR-0431 §5): one op that runs the unit,
    logs its outputs' materializations when it changed them, and answers Airflow through its tags."""

    def execute(self, spec, lines, status=0, tags=None, check=None):
        import run_jobs
        from dagster import DagsterInstance

        stand = Stand(lines, status, check)
        instance = DagsterInstance.ephemeral()
        self.addCleanup(instance.dispose)
        result = run_jobs.run_job(spec, transport=stand).execute_in_process(instance=instance, tags=tags or {},
                                                                           raise_on_error=False)
        run = instance.get_run_by_id(result.run_id)
        materialized = {event.asset_key: event for event in result.asset_materializations_for_node("run")}
        return result, run.tags, materialized, stand.asked

    def spec(self, reconciles=False):
        import observe_assets

        specs = observe_assets.job_specs.load_specs()
        if reconciles:
            spec = next(spec for spec in specs if spec.reconciles)
        else:
            # A collector: its outputs are its Silver refresh's too, which no asset definition could share.
            spec = next(spec for spec in specs if spec.job_id == "rt_molit_real_transaction_collect")
        # These runs answer Airflow; at `dagster` a failed try waits RETRY_DELAY_MINUTES in process (the
        # merge queue's 15 minutes ran out, 2026-11-22). decided_by_dagster below covers that side.
        return dataclasses.replace(spec, dagster_stage="proxied")

    def keys(self, spec):
        import observe_assets

        return {observe_assets.asset_key(dataset) for dataset in spec.outputs}

    def test_a_changed_run_materializes_every_output_and_says_changed(self):
        import observe_assets

        spec = self.spec()
        first = observe_assets.asset_key(spec.outputs[0])
        result, tags, materialized, asked = self.execute(spec, [
            "loading",
            pipes_line("report_asset_materialization",
                       {"asset_key": first.to_user_string(), "metadata": {"rows": {"raw_value": 7, "type": "int"}}}),
            "foundation-job-outcome changed"], tags={"foundation/run-kind": ""})
        self.assertTrue(result.success)
        self.assertEqual(asked, [spec.job_id], "a clock start sends the job id alone")
        self.assertEqual(set(materialized), self.keys(spec))
        self.assertEqual(materialized[first].metadata["rows"].value, 7)
        self.assertEqual(tags["foundation/job-outcome"], "changed")
        self.assertEqual(tags["foundation/run"], "job")
        # Root ADR-0605: the pool is the op's own Dagster pool, not a tag (default_pool is no pool).
        import observe_assets  # noqa: PLC0415
        import run_jobs  # noqa: PLC0415
        self.assertNotIn("foundation/pool", tags)
        pool = run_jobs.run_job(spec, transport=Stand([])).graph.node_defs[0].pool
        self.assertEqual(pool, None if spec.pool == observe_assets.job_specs.DEFAULT_POOL else spec.pool)

    def test_a_withheld_run_materializes_nothing_and_says_so(self):
        for outcome in ("unchanged", "waiting a release build is running", "skipped paused"):
            with self.subTest(outcome):
                result, tags, materialized, asked = self.execute(self.spec(), [f"foundation-job-outcome {outcome}"])
                self.assertTrue(result.success)
                self.assertEqual(materialized, {})
                self.assertEqual(tags["foundation/job-outcome"], outcome.split()[0])
                self.assertEqual(asked, [f"{self.spec().job_id} triggered"], "a run without a kind is an operator's")

    def test_a_failed_run_fails_and_says_failed(self):
        result, tags, materialized, _ = self.execute(self.spec(), ["foundation-job-outcome failed systemd result=timeout"], 1)
        self.assertFalse(result.success)
        self.assertEqual((tags["foundation/job-outcome"], materialized), ("failed", {}))

    def test_the_kind_airflow_sent_reaches_the_forced_command_and_nothing_else_does(self):
        kind = "requested 11111111-1111-4111-8111-111111111111"
        _, _, _, asked = self.execute(self.spec(), ["foundation-job-outcome unchanged"], tags={"foundation/run-kind": kind})
        self.assertEqual(asked, [f"{self.spec().job_id} {kind}"])
        result, _, _, asked = self.execute(self.spec(), ["foundation-job-outcome changed"],
                                           tags={"foundation/run-kind": "triggered; systemctl stop x"})
        self.assertFalse(result.success)
        self.assertEqual(asked, [], "a kind the forced command does not read is never sent")

    def test_a_run_never_speaks_for_a_dataset_it_does_not_write(self):
        result, _, materialized, _ = self.execute(self.spec(), [
            pipes_line("report_asset_materialization", {"asset_key": "iceberg/gold/someone_elses", "metadata": {}}),
            "foundation-job-outcome changed"])
        self.assertFalse(result.success)
        self.assertEqual(materialized, {})

    def shadow_build(self):
        """A lane whose output carries a declared `takeover_equal` check. No lane declares one since the last
        takeover moved to AWS, whose verdict is the T17 compare (W129); the 토지 소유 build declares it here, as its
        definition did while it shadowed, so the check's machinery is still held to what it did."""
        import asset_checks
        import observe_assets

        real = asset_checks.definitions
        shadow = {"asset": "gold-parcel-ownership-versions", "check": "takeover_equal", "blocking": True,
                  "sido": "41", "reads": ["silver-land-ownership"]}
        patcher = mock.patch.object(asset_checks, "definitions", lambda: {**real(), "synthetic-shadow": [shadow]})
        patcher.start()
        self.addCleanup(patcher.stop)
        return next(spec for spec in observe_assets.job_specs.load_specs()
                    if spec.job_id == "gold_parcel_ownership_versions_build")

    def check_line(self, asset_key, check_name="takeover_equal", passed=False):
        return pipes_line("report_asset_check", {
            "asset_key": asset_key, "check_name": check_name, "passed": passed,
            "metadata": {"outcome": {"raw_value": "not equal", "type": "__infer__"}}})

    def evaluations(self, result):
        return [event.event_specific_data for event in result.all_events
                if event.event_type_value == "ASSET_CHECK_EVALUATION"]

    def execute_with_instance(self, spec, lines, instance):
        import run_jobs

        return run_jobs.run_job(spec, transport=Stand(lines, 0, None)).execute_in_process(
            instance=instance, raise_on_error=False)

    def test_a_shadow_build_logs_the_takeover_verdict_its_unit_reported(self):
        # Root ADR-0564 §6-3: the unit judges its own shadow commit; the op logs that as the check,
        # at the severity its declaration gives (blocking: ERROR).
        from dagster import AssetCheckSeverity

        spec = self.shadow_build()
        result, tags, materialized, _ = self.execute(spec, [
            self.check_line("iceberg/gold/parcel_ownership"), "foundation-job-outcome changed"])
        self.assertTrue(result.success)
        self.assertEqual(tags["foundation/job-outcome"], "changed")
        (evaluation,) = self.evaluations(result)
        self.assertEqual((evaluation.asset_key.to_user_string(), evaluation.check_name, evaluation.passed,
                          evaluation.severity),
                         ("iceberg/gold/parcel_ownership", "takeover_equal", False,
                          AssetCheckSeverity.ERROR))
        self.assertEqual(evaluation.metadata["outcome"].value, "not equal")
        self.assertIn(evaluation.asset_key, materialized, "the commit it judged is materialized too")

    def test_a_run_that_kept_the_head_still_logs_the_verdict_it_ran(self):
        result, tags, materialized, _ = self.execute(self.shadow_build(), [
            self.check_line("iceberg/gold/parcel_ownership", passed=True),
            "foundation-job-outcome unchanged"])
        self.assertTrue(result.success)
        self.assertEqual((tags["foundation/job-outcome"], materialized), ("unchanged", {}))
        self.assertEqual([evaluation.passed for evaluation in self.evaluations(result)], [True])

    def test_a_run_never_judges_a_check_its_unit_does_not_own(self):
        for spec, line in (
                (self.shadow_build(), self.check_line("iceberg/gold/parcel_ownership", "rows_valid_per_sido")),
                (self.shadow_build(), self.check_line("iceberg/silver/land_ownership", passed=True)),
                (self.spec(), self.check_line("iceberg/" + self.spec().outputs[0][1].replace(".", "/")))):
            with self.subTest(line=line):
                result, _, materialized, _ = self.execute(spec, [line, "foundation-job-outcome changed"])
                self.assertFalse(result.success)
                self.assertEqual(materialized, {}, "nothing is logged before the report is refused")

    def quality_job(self):
        import observe_assets

        return next(spec for spec in observe_assets.job_specs.load_specs() if spec.job_id == "data_quality")

    def contract_line(self, severity, passed=False, check_name="contract_columns_present",
                      asset_key="iceberg/gold/building_panel"):
        params = {"asset_key": asset_key, "check_name": check_name, "passed": passed,
                  "metadata": {"missing_columns": {"raw_value": "pnu", "type": "__infer__"}}}
        if severity is not None:
            params["severity"] = severity
        return pipes_line("report_asset_check", params)

    def test_the_quality_job_logs_a_contract_check_on_a_table_others_write_at_its_unit_s_severity(self):
        # Root ADR-0609 §2: judging what others write is the quality job's work; its unit says whether
        # the contract is enforced (ERROR) or still report-only (WARN). A report-only failure ends the
        # run well.
        from dagster import AssetCheckSeverity

        result, tags, materialized, _ = self.execute(self.quality_job(), [
            self.contract_line("WARN"), "foundation-job-outcome unchanged"])
        self.assertTrue(result.success)
        self.assertEqual(tags["foundation/job-outcome"], "unchanged")
        (evaluation,) = self.evaluations(result)
        self.assertEqual((evaluation.asset_key.to_user_string(), evaluation.check_name, evaluation.passed,
                          evaluation.severity),
                         ("iceberg/gold/building_panel", "contract_columns_present", False, AssetCheckSeverity.WARN))
        self.assertEqual(evaluation.metadata["missing_columns"].value, "pnu")
        self.assertEqual(materialized, {}, "judging a table is not writing it")

    def test_an_enforced_failure_fails_the_run_and_dagster_still_records_it(self):
        # The failure that fails the quality job's run is the one Dagster must show: its evaluations are
        # logged before the run fails, the ERROR and every other result of the run.
        import run_jobs
        import takeover_checks
        from dagster import AssetCheckKey, AssetCheckSeverity, AssetKey, DagsterInstance

        instance = DagsterInstance.ephemeral()
        self.addCleanup(instance.dispose)
        result = run_jobs.run_job(self.quality_job(), transport=Stand([
            self.contract_line("ERROR"),
            self.contract_line("WARN", passed=True, asset_key="iceberg/gold/parcel_panel"),
            "foundation-job-outcome failed 1 contract checks failed"], 1, None)).execute_in_process(
                instance=instance, raise_on_error=False)
        self.assertFalse(result.success)
        self.assertEqual(instance.get_run_by_id(result.run_id).tags["foundation/job-outcome"], "failed")
        found = {}
        for path in (["iceberg", "gold", "building_panel"], ["iceberg", "gold", "parcel_panel"]):
            key = AssetCheckKey(AssetKey(path), "contract_columns_present")
            _, evaluation = takeover_checks.reported_evaluation(instance, key, "a later check run")
            found["/".join(path)] = (evaluation.passed, evaluation.severity,
                                     evaluation.metadata[run_jobs.FAILED_RUN].value)
        self.assertEqual(found, {"iceberg/gold/building_panel": (False, AssetCheckSeverity.ERROR, result.run_id),
                                 "iceberg/gold/parcel_panel": (True, AssetCheckSeverity.WARN, result.run_id)})

    def test_a_failed_shadow_build_logs_no_verdict(self):
        result, tags, _, _ = self.execute(self.shadow_build(), [
            self.check_line("iceberg/gold/parcel_register_master", passed=True),
            "foundation-job-outcome failed the commit did not land"], status=1)
        self.assertFalse(result.success)
        self.assertEqual((tags["foundation/job-outcome"], self.evaluations(result)), ("failed", []))

    def test_a_report_the_run_may_not_make_tags_it_failed_not_its_own_outcome(self):
        result, tags, _, _ = self.execute(self.shadow_build(), [
            self.check_line("iceberg/gold/parcel_register_masters", passed=True), "foundation-job-outcome unchanged"])
        self.assertFalse(result.success)
        self.assertEqual(tags["foundation/job-outcome"], "failed")

    def test_a_contract_check_without_a_severity_or_of_another_job_is_refused(self):
        for spec, line in (
                (self.quality_job(), self.contract_line(None)),
                (self.quality_job(), self.contract_line("INFO")),
                (self.quality_job(), self.contract_line("WARN", check_name="takeover_equal",
                                                        asset_key="iceberg/gold/parcel_register_master")),
                (self.shadow_build(), self.contract_line("WARN", asset_key="iceberg/gold/parcel_register_master"))):
            with self.subTest(line=line):
                result, _, _, _ = self.execute(spec, [line, "foundation-job-outcome unchanged"])
                self.assertFalse(result.success)
                self.assertEqual(self.evaluations(result), [])

    def test_the_check_run_alone_restates_the_build_s_evaluation_never_its_own(self):
        import takeover_checks
        from dagster import AssetCheckKey, AssetKey, DagsterInstance

        instance = DagsterInstance.ephemeral()
        self.addCleanup(instance.dispose)
        key = AssetCheckKey(AssetKey(["iceberg", "gold", "parcel_ownership"]), "takeover_equal")
        self.assertIsNone(takeover_checks.reported_evaluation(instance, key, "any"))
        built = self.execute_with_instance(self.shadow_build(), [
            self.check_line("iceberg/gold/parcel_ownership", passed=True),
            "foundation-job-outcome changed"], instance)
        found = takeover_checks.reported_evaluation(instance, key, "a later check run")
        self.assertEqual((found[0], found[1].passed), (built.run_id, True))
        self.assertIsNone(takeover_checks.reported_evaluation(instance, key, built.run_id),
                          "a run never re-states itself")

    def test_the_unit_names_the_check_s_asset_as_dagster_does(self):
        import importlib.util as util

        import observe_assets

        spec = util.spec_from_file_location("gold_takeover_check", PLATFORM / "scripts" / "ops" / "gold_takeover_check.py")
        unit = util.module_from_spec(spec)
        spec.loader.exec_module(unit)
        keys = observe_assets.node_keys(observe_assets.contracts()[1])
        for node, table in (("gold-parcel-register-masters-versions", "gold.parcel_register_master"),
                            ("gold-parcel-demolitions-versions", "gold.parcel_demolition"),
                            ("gold-parcel-energy-versions", "gold.parcel_energy_use")):
            with self.subTest(node=node):
                params = unit.report(table, "41", 0, {}, {})["params"]
                self.assertEqual(params["asset_key"], keys[node].to_user_string())
        import takeover_checks
        self.assertEqual(unit.CHECK, takeover_checks.TAKEOVER_EQUAL)

    def decided_by_dagster(self):
        """A Silver refresh with a check, as if Dagster decided it and it were switched on: the broker loads were the
        last Silver refreshes the host ran (W121g), and the host's rule for one stands until the host-removal PR."""
        import observe_assets

        spec = next(spec for spec in observe_assets.job_specs.load_specs() if spec.check_service)
        return dataclasses.replace(spec, dagster_stage="dagster", retries=0, enabled=True)

    def test_a_job_dagster_decides_checks_first_and_a_run_with_nothing_to_do_never_starts_its_unit(self):
        # Root ADR-0565 §3, ADR-0277: Airflow's `check` task did this before `run`; without it every
        # unchanged Silver lane would start its unit and wait for the spark pool to find nothing.
        spec = self.decided_by_dagster()
        result, tags, materialized, asked = self.execute(
            spec, ["foundation-job-outcome changed"], check=["nothing new", "foundation-job-check unchanged"])
        self.assertTrue(result.success)
        self.assertEqual(asked, [f"{spec.job_id} check"], "the unit is not started")
        self.assertEqual((tags["foundation/job-outcome"], materialized), ("unchanged", {}))

    def test_any_other_check_answer_or_none_lets_the_run_decide(self):
        spec = self.decided_by_dagster()
        for check in (["foundation-job-check changed"], ["no line at all"], None):
            with self.subTest(check=check):
                result, tags, _, asked = self.execute(spec, ["foundation-job-outcome changed"], check=check)
                self.assertTrue(result.success)
                self.assertEqual(asked, [f"{spec.job_id} check", f"{spec.job_id} triggered"])
                self.assertEqual(tags["foundation/job-outcome"], "changed")

    def test_a_proxied_job_is_not_checked_or_retried_here(self):
        # Airflow's `check` task and its retries still surround a proxied job's `run`; doing either here
        # too would check twice and retry (retries + 1) squared times.
        import run_jobs

        spec = dataclasses.replace(self.decided_by_dagster(), dagster_stage="proxied", retries=2)
        _, _, _, asked = self.execute(spec, ["foundation-job-outcome unchanged"], check=["foundation-job-check unchanged"])
        self.assertEqual(asked, [f"{spec.job_id} triggered"])
        self.assertIsNone(run_jobs.run_job(spec, transport=Stand([])).graph.node_defs[0].retry_policy)

    def test_a_job_dagster_decides_is_retried_as_airflow_retried_it(self):
        import observe_assets
        import run_jobs

        spec = dataclasses.replace(self.decided_by_dagster(), retries=2)
        policy = run_jobs.run_job(spec, transport=Stand([])).graph.node_defs[0].retry_policy
        self.assertEqual((policy.max_retries, policy.delay), (2, 60 * observe_assets.job_specs.RETRY_DELAY_MINUTES))

    def test_every_job_s_dagster_job_loads_in_one_repository(self):
        # 2026-11-13 22:40Z: #1384 proxied five jobs, each op was named `run`, and Dagster refused the
        # repository ("Conflicting definitions ... with name 'run'"); the code location did not load.
        # Every enabled job is made proxied here: the most Dagster jobs one repository can hold.
        import observe_assets
        import run_jobs
        from dagster import Definitions

        jobs, graph = (copy.deepcopy(value) for value in observe_assets.contracts())
        for job in jobs["jobs"]:
            if job["enabled"]:
                job["dagster_stage"] = "proxied"
        built = run_jobs.run_jobs(jobs, graph, transport=Stand([]))
        self.assertGreater(len(built), 1)
        definitions = Definitions(jobs=built)
        # What a code server does when it loads the location; it raised for the duplicate op.
        Definitions.validate_loadable(definitions)
        repository = definitions.get_repository_def()
        self.assertEqual({job.name for job in built} - {job.name for job in repository.get_all_jobs()}, set())
        for job in built:
            self.assertEqual([node.name for node in job.graph.nodes], ["run"], "the step is `run` in every job")

    def test_the_reconcilers_owed_runs_go_back_to_airflow(self):
        spec = self.spec(reconciles=True)
        reconciled = spec.reconciles[0]
        result, tags, _, _ = self.execute(spec, [f"foundation-asset-owed {reconciled} 0123456789abcdef",
                                                 "foundation-asset-owed not_reconciled 0123456789abcdef",
                                                 "foundation-job-outcome unchanged"])
        self.assertTrue(result.success)
        self.assertEqual(json.loads(tags["foundation/asset-owed"]), [[reconciled, "0123456789abcdef"]])


@unittest.skipUnless(HAS_DAGSTER, NEEDS_DAGSTER)
class TheForcedCommandOverSshTest(unittest.TestCase):
    """run_jobs.ForcedCommand against an SSH server standing in for the host: the request is the one
    command, the host key is pinned from the connection, and the journal and exit status come back."""

    def setUp(self):
        import paramiko
        from cryptography.hazmat.primitives import serialization
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

        def key():
            text = Ed25519PrivateKey.generate().private_bytes(
                serialization.Encoding.PEM, serialization.PrivateFormat.OpenSSH, serialization.NoEncryption()).decode()
            return text, paramiko.Ed25519Key.from_private_key(io.StringIO(text))

        self.client_text, self.client_key = key()
        _, self.host_key = key()
        _, self.other_host_key = key()
        self.asked = []
        self.listener = socket.socket()
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen(1)
        self.addCleanup(self.listener.close)
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        import paramiko

        test = self
        executed = threading.Event()

        class Host(paramiko.ServerInterface):
            def check_auth_publickey(self, username, key):
                ok = username == "foundation-scheduler" and key.asbytes() == test.client_key.asbytes()
                return paramiko.AUTH_SUCCESSFUL if ok else paramiko.AUTH_FAILED

            def get_allowed_auths(self, username):
                return "publickey"

            def check_channel_request(self, kind, chanid):
                return paramiko.OPEN_SUCCEEDED

            def check_channel_exec_request(self, channel, command):
                test.asked.append(command.decode())
                executed.set()
                return True

        try:
            connection, _ = self.listener.accept()
        except OSError:
            return
        # The client's close ends the transport; closing it from here races its own reader thread.
        transport = paramiko.Transport(connection)
        transport.add_server_key(self.host_key)
        try:
            transport.start_server(server=Host())
        except paramiko.SSHException:
            return
        channel = transport.accept(20)
        # The run streams once its exec request is answered, as the forced command's journal does.
        if channel is not None and executed.wait(20):
            channel.sendall(b"journal line\nfoundation-job-outcome changed\n")
            channel.send_exit_status(0)
            channel.close()

    def connection(self, host_key):
        return {"conn_type": "ssh", "host": "127.0.0.1", "port": self.listener.getsockname()[1],
                "login": "foundation-scheduler",
                "extra": {"private_key": self.client_text, "host_key": f"{host_key.get_name()} {host_key.get_base64()}",
                          "allow_host_key_change": False}}

    def test_the_request_is_the_one_command_and_the_run_comes_back(self):
        import run_jobs

        lines, wait = run_jobs.ForcedCommand(self.connection(self.host_key), idle_seconds=20).start("asset_reconcile triggered")
        self.assertEqual(list(lines), ["journal line\n", "foundation-job-outcome changed\n"])
        self.assertEqual(wait(), 0)
        self.assertEqual(self.asked, ["asset_reconcile triggered"])

    def test_a_host_that_is_not_the_pinned_one_is_refused(self):
        import paramiko
        import run_jobs

        with self.assertRaises(paramiko.SSHException):
            run_jobs.ForcedCommand(self.connection(self.other_host_key), idle_seconds=20).start("asset_reconcile")
        self.assertEqual(self.asked, [])

    def test_the_connection_comes_from_the_runtime_environment(self):
        import run_jobs
        from dagster import Failure

        with mock.patch.dict(os.environ, {"FOUNDATION_HOST_CONNECTION": json.dumps(self.connection(self.host_key))}):
            self.assertEqual(run_jobs.ForcedCommand.from_environment(60).connection["login"], "foundation-scheduler")
        with mock.patch.dict(os.environ, {}, clear=True), self.assertRaisesRegex(Failure, "does not hold"):
            run_jobs.ForcedCommand.from_environment(60)


if __name__ == "__main__":
    unittest.main()

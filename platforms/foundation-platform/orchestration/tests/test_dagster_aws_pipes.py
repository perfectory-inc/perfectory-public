"""Under Dagster's PipesSubprocessClient, the real collect_lane.collect with a fake publisher that writes the Pipes
messages foundation_publisher_core::pipes writes (W119c;
foundation_dagster/lanes.py): what the command reports is the step's result, with the run's state facts and data version
added, and the step reports what the command did not. Dagster wants every selected asset of a step that opened a
session, so a run whose command ran materializes, whether it wrote, read nothing new or waits for an input.

The lanes are test_dagster_aws_collectors.py's `load`, with the contract's pauses cleared.
"""

import copy
import json
import os
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

from fake_aws import fake_boto3, fake_module

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

AWS = pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"


def collectors():
    """test_dagster_aws_collectors, imported when a test runs, as the other lane tests import it (its `load` puts the
    code location's folders on sys.path)."""
    import test_dagster_aws_collectors

    return test_dagster_aws_collectors


def catalog_client(job_id):
    """The parameters lane `job_id` reads its client of the catalog from."""
    import test_aws_collect_lane as plain

    _, collect_lane = collectors().load()
    name = json.loads(collect_lane.LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))["name"]
    return {**{f"/{name}/principal/{job_id}/{field}": plain.CLIENT[field] for field in ("client_id", "client_secret")},
            **{f"/{name}/catalog/{field}": plain.CLIENT[field] for field in ("token_uri", "scope", "catalog_uri", "warehouse")}}


# A publisher command as foundation_publisher_core::pipes reports under a Pipes session: the bootstrap variables
# (base64 of zlib-compressed JSON) name its messages file and its context; it writes `opened`, the lane's checks named
# by the context's extras, a materialization of each of the run's assets when it changed something, then `closed`.
PIPES_PUBLISHER = """
import base64, json, os, pathlib, sys, zlib


def param(name):
    return json.loads(zlib.decompress(base64.b64decode(os.environ[name])))


context = param("DAGSTER_PIPES_CONTEXT")
context = json.loads(pathlib.Path(context["path"]).read_text()) if "path" in context else context["data"]
extras, word = context["extras"], os.environ["FAKE_WORD"]
state = pathlib.Path(os.environ[os.environ["FAKE_PREFIX"] + "_STATE_DIR"])
(state / "state.json").write_text(json.dumps({"run": word}))


def message(method, params):
    return json.dumps({"__dagster_pipes_version": "0.1", "method": method, "params": params})


def metadata(entries):
    return {name: {"raw_value": value, "type": "__infer__"} for name, value in entries.items()}


def check(name, passed, entries):
    # As the publisher: a check its session does not name is not reported.
    if name in extras:
        lines.append(message("report_asset_check", {"asset_key": extras["check_asset_key"], "check_name": extras[name],
                                                    "passed": passed, "severity": "ERROR", "metadata": metadata(entries)}))


summary = {"outcome": word, "summary": json.loads(os.environ.get("FAKE_SUMMARY", '{"requests": 3}'))}
lines = [message("opened", {"extras": {}})]
if word == "not-ready":
    check("ready_check", False, {"waits for": "the source's first release"})
    word = "waiting"
else:
    if word == "changed-not-whole":
        check("ready_check", False, {"waits for": "the other doors"})
        word = summary["outcome"] = "changed"
    check("done_check", word in ("changed", "unchanged", "waiting", "skipped"), summary)
if word in ("changed", "unchanged", "waiting", "skipped"):
    for key in context["asset_keys"]:
        # What the publisher records of a table it committed (pipes::record): the snapshot that changed its rows.
        snapshot = json.loads(os.environ.get("FAKE_SNAPSHOTS", "{}")).get(key)
        recorded = {**summary, "snapshot_id": snapshot} if snapshot else summary
        lines.append(message("report_asset_materialization", {"asset_key": key, "metadata": metadata(recorded),
                                                              "data_version": None}))
lines.append(message("closed", {}))
if word != "silent":
    with open(param("DAGSTER_PIPES_MESSAGES")["path"], "a", encoding="utf-8") as messages:
        messages.write("".join(line + "\\n" for line in lines))
print("foundation-job-outcome " + word)
sys.exit(int(os.environ.get("FAKE_EXIT", "0")))
"""


# A versions build's command told to rehearse: its summary in the run's output folder, a word, and no Pipes message.
REHEARSED = """
import json, os, pathlib

prefix = "FOUNDATION_PLATFORM_GOLD_VERSIONS"
assert os.environ[prefix + "_REHEARSAL"] == "1"
(pathlib.Path(os.environ[prefix + "_OUTPUT_DIR"]) / "summary.json").write_text(json.dumps({
    "outcome": os.environ["FAKE_OUTCOME"], "diff": {"added": 0, "changed": 0, "removed": 0}, "moved_inputs": [],
    "checks": [{"samples": ["a row"]}]}))
print("foundation-job-outcome unchanged")
"""


# The publisher told to roll a lane back: it says the command and the settings it was given.
ROLLED_BACK = """
import json, os, pathlib, sys

given = {name: value for name, value in os.environ.items() if "_BY_PNU_SERVING_" in name or "_EDITION_" in name}
pathlib.Path(os.environ["FAKE_SAID"]).write_text(json.dumps([sys.argv[1:], given]))
"""


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class UnderPipes(unittest.TestCase):
    """W119c: the real collect_lane.collect, launched by definitions.pipes_launcher's PipesSubprocessClient."""

    JOB = "juso_electronic_map"

    def run_lane(self, word, exit_code=0, instance=None, store=None, step_retry=None, catalog=None, snapshots=None,
                 summary=None, tags=None):
        import test_aws_collect_lane as plain

        module, collect_lane = collectors().load(step_retry=step_retry or collectors().ONE_ATTEMPT)
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.JOB)
        # As a lane that keeps its state in an object of its own.
        contract = copy.deepcopy(collect_lane.contract())
        lane = contract["collect"]["lanes"][self.JOB]
        del lane["state"]
        prefix = collect_lane.state_prefix(contract, self.JOB)
        if store is None:
            store = plain.Store({f"{prefix}aws/20261127T000000Z-r0.tar.gz": plain.tarball({"state.json": b"{}"})})
        real = collect_lane.collect
        with tempfile.TemporaryDirectory() as scratch:
            fake = pathlib.Path(scratch) / "publisher.py"
            fake.write_text(PIPES_PUBLISHER, encoding="utf-8")

            def collect(job_id, run_id, secrets, parameters, vendor, log, launch):
                return real(job_id, run_id, plain.secrets_for(*lane["secrets"]), plain.Parameters(catalog or {}),
                            plain.Vendor(), log, launch,
                            program=[sys.executable, str(fake)], store_factory=lambda credentials: store)

            env = {"FAKE_PREFIX": lane["env_prefix"], "FAKE_WORD": word, "FAKE_EXIT": str(exit_code),
                   "FAKE_SNAPSHOTS": json.dumps(snapshots or {}),
                   **({"FAKE_SUMMARY": json.dumps(summary)} if summary else {})}
            with mock.patch.object(collect_lane, "collect", collect), \
                    mock.patch.object(collect_lane, "contract", lambda: contract), \
                    collectors().built_before(module), fake_boto3(), mock.patch.dict(os.environ, env):
                return dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags), store

    def checks(self, result):
        return {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data
                for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}

    def versions(self, result):
        return {event.asset_key.to_user_string(): (event.materialization.tags or {}).get("dagster/data_version")
                for event in result.get_asset_materialization_events()}

    def materializations(self, result):
        return {event.asset_key.to_user_string(): event.materialization.metadata
                for event in result.get_asset_materialization_events()}

    def test_what_the_command_reports_is_the_result_with_the_run_s_state_facts(self):
        result, store = self.run_lane("changed")
        self.assertTrue(result.success)
        checks = self.checks(result)
        self.assertEqual({name: check.passed for name, check in checks.items()}, {"ready": True, "collected": True})
        (written,) = store.puts
        done = checks["collected"].metadata
        self.assertEqual(done["summary"].value, {"requests": 3}, "the command's run summary")
        self.assertEqual(done["state_written"].value, written, "the run's own facts are added")
        materialized = self.materializations(result)
        self.assertEqual(set(materialized), {f"collect/{self.JOB}", f"source_read/{self.JOB}"})
        self.assertEqual(materialized[f"collect/{self.JOB}"]["summary"].value, {"requests": 3})
        self.assertEqual(materialized[f"collect/{self.JOB}"]["state_written"].value, written)
        self.assertEqual(self.versions(result)[f"collect/{self.JOB}"], result.run_id, "it wrote: a new version")

    def test_a_quiet_run_materializes_at_the_version_of_the_run_that_last_wrote(self):
        instance = dagster.DagsterInstance.ephemeral()
        wrote, _ = self.run_lane("changed", instance=instance)
        result, _ = self.run_lane("unchanged", instance=instance)
        self.assertTrue(result.success)
        self.assertEqual({name: check.passed for name, check in self.checks(result).items()},
                         {"ready": True, "collected": True})
        materialized = self.materializations(result)
        self.assertEqual(materialized[f"collect/{self.JOB}"]["summary"].value, {"requests": 3})
        self.assertEqual(self.versions(result), {f"collect/{self.JOB}": wrote.run_id, f"source_read/{self.JOB}": None})

    def test_a_command_not_ready_fails_ready_and_the_step_fills_collected(self):
        result, store = self.run_lane("not-ready")
        self.assertTrue(result.success)
        checks = self.checks(result)
        self.assertEqual({name: check.passed for name, check in checks.items()}, {"ready": False, "collected": False})
        self.assertEqual(checks["ready"].metadata["waits for"].value, "the source's first release")
        self.assertEqual(checks["collected"].severity, dagster.AssetCheckSeverity.WARN)
        self.assertEqual(self.versions(result), {f"collect/{self.JOB}": "waiting"},
                         "its command ran: materialized, at the waiting version here (the asset had none)")
        self.assertEqual(len(store.puts), 1, "its state goes back all the same")

    def test_a_load_whose_command_waits_succeeds(self):
        # 2026-12-10 15:34-15:36Z: three versions builds whose Silver the reconciler had made again, empty, said they
        # wait, and each run failed: "did not yield or return expected outputs" (Dagster 1.13.27 open_pipes_session
        # makes every selected output required, skippable or not). A wait is no failure: the run succeeds, its ready
        # check fails, and the waiting cron asks again (start_condition).
        _, collect_lane = collectors().load()
        self.JOB = "industrial_land_sale_notice_silver"
        result, _ = self.run_lane("not-ready", catalog=catalog_client(self.JOB))
        self.assertTrue(result.success)
        self.assertFalse(self.checks(result)["ready"].passed)
        self.assertTrue(self.versions(result), "every table of the load is materialized")
        self.assertEqual(set(self.versions(result).values()), {collect_lane.WAITING})

    def test_the_tables_a_family_run_stopped_before_stay_owed_and_the_approved_plan_does_not_take_it_for_done(self):
        # The run names the tables it finished (W121g), and the publisher reports every table it was asked for: on
        # 2026-12-05 and -08 those it never reached were recorded as built by the new code. An ordinary run succeeds and
        # its condition asks for them again (cut_off); the plan's fails, and Dagster's run retries go on from it.
        module, collect_lane = collectors().load()
        self.JOB = "silver_refresh_hub_lane_family"
        keys = module.lane_keys(self.JOB, {"started_by": "inputs"}, collect_lane.lakekeeper_declaration())
        table, its_current = finished = keys[:2]
        self.assertEqual(its_current.path[-1], f"{table.path[-1]}__current")
        name = ".".join(table.path[1:])
        for planned in (False, True):
            with self.subTest(planned=planned):
                instance = dagster.DagsterInstance.ephemeral()
                result, _ = self.run_lane(
                    "changed", instance=instance, catalog=catalog_client(self.JOB),
                    snapshots={table.to_user_string(): "101"}, summary={"tables": [name], "left_out": {name: ["209903"]}},
                    tags={collect_lane.PLAN_TAG: f"{self.JOB}@0"} if planned else None)
                self.assertEqual(result.success, not planned)
                made = self.materializations(result)
                self.assertEqual({key: metadata["left_out"].value for key, metadata in made.items() if "left_out" in metadata},
                                 {table.to_user_string(): "209903"}, "the month its lane could not load yet")
                outcomes = {key: metadata["outcome"].value for key, metadata in made.items()}
                self.assertEqual(outcomes, {key.to_user_string(): "changed" if key in finished else collect_lane.WAITING
                                            for key in keys})
                self.assertEqual([key for key in keys if module.alerts.settled(instance, key)], [its_current],
                                 "the finished table's rows wait on its candidate")
                self.assertEqual({event.asset_check_evaluation_data.asset_key: event.asset_check_evaluation_data.passed
                                  for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"
                                  and event.asset_check_evaluation_data.check_name == module.WITHIN_TIME_LIMIT},
                                 {key: key in finished for key in keys})
                self.assertFalse(collect_lane.NO_RUN_RETRY.items() <= instance.get_run_by_id(result.run_id).tags.items())

    def test_a_command_that_wrote_and_waits_for_more_is_a_run_that_wrote_and_is_asked_again(self):
        result, store = self.run_lane("changed-not-whole")
        self.assertTrue(result.success)
        checks = self.checks(result)
        self.assertEqual({name: check.passed for name, check in checks.items()}, {"ready": False, "collected": True},
                         "the failed ready check is what the waiting tick asks for again")
        self.assertEqual(checks["ready"].metadata["waits for"].value, "the other doors")
        self.assertEqual(self.versions(result)[f"collect/{self.JOB}"], result.run_id, "it wrote: a new version")

    def rehearse(self, outcome, job_id="gold_building_profile_versions_build"):
        """A versions build's rehearsal job, whether or not the contract lets a person start that lane's, its command a fake
        that writes the build's summary."""
        import test_aws_collect_lane as plain

        module, collect_lane = collectors().load()
        platform = collect_lane.contract()
        rehearsal = module.rehearsal_lane.rehearsal_job(job_id, platform["collect"]["lanes"][job_id], platform,
                                                        collect_lane.jobs(), module.pipes_launcher)
        name = json.loads(collect_lane.LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))["name"]
        client = {**{f"/{name}/principal/{job_id}/{field}": plain.CLIENT[field] for field in ("client_id", "client_secret")},
                  **{f"/{name}/catalog/{field}": plain.CLIENT[field]
                     for field in ("token_uri", "scope", "catalog_uri", "warehouse")}}
        real = collect_lane.collect
        with tempfile.TemporaryDirectory() as scratch:
            fake = pathlib.Path(scratch) / "publisher.py"
            fake.write_text(REHEARSED, encoding="utf-8")

            def collect(job, run_id, secrets, parameters, vendor, log, launch):
                return real(job, run_id, plain.secrets_for(), plain.Parameters(client), plain.Vendor(), log, launch,
                            program=[sys.executable, str(fake)], store_factory=lambda credentials: plain.Store({}))

            with mock.patch.object(collect_lane, "collect", collect), fake_boto3(), \
                    mock.patch.object(collect_lane.run_usage, "command_usage", return_value={"peak_rss_kib": 2048, "cpu_seconds": 9.5}), \
                    mock.patch.dict(os.environ, {"FAKE_OUTCOME": outcome}):
                return rehearsal.execute_in_process(raise_on_error=False)

    def test_a_rehearsal_records_its_diff_and_materializes_nothing(self):
        result = self.rehearse("rehearsed")
        self.assertTrue(result.success)
        self.assertEqual(self.materializations(result), {}, "the lane's inputs and code version stay as they were")
        self.assertEqual(self.checks(result), {})
        (output,) = [event for event in result.all_events if event.event_type_value == "STEP_OUTPUT"]
        facts = output.event_specific_data.metadata["rehearsal"].value
        self.assertEqual((facts["diff"], facts["moved_inputs"]), ({"added": 0, "changed": 0, "removed": 0}, []))
        self.assertNotIn("checks", facts, "a check's samples stay out of the log")
        self.assertEqual((facts["peak_rss_mib"], facts["cpu_seconds"]), (2, 9.5))

    def test_a_rehearsal_whose_build_was_held_fails(self):
        self.assertFalse(self.rehearse("held").success)

    def roll_back(self, config, instance=None, job_id="by_pnu_parcel_energy_bake"):
        """(the rollback run of a by-PNU lane, the parcel energy lane's by default, what its command was given or None)."""
        import test_aws_collect_lane as plain

        module, collect_lane = collectors().load()
        name = json.loads(collect_lane.LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))["name"]
        client = {**{f"/{name}/principal/{job_id}/{field}": plain.CLIENT[field] for field in ("client_id", "client_secret")},
                  **{f"/{name}/catalog/{field}": plain.CLIENT[field]
                     for field in ("token_uri", "scope", "catalog_uri", "warehouse")}}
        real = collect_lane.collect
        with tempfile.TemporaryDirectory() as scratch:
            fake, said = pathlib.Path(scratch) / "publisher.py", pathlib.Path(scratch) / "said.json"
            fake.write_text(ROLLED_BACK, encoding="utf-8")

            def collect(job, run_id, secrets, parameters, vendor, log, launch):
                return real(job, run_id, plain.secrets_for(), plain.Parameters(client), plain.Vendor(), log, launch,
                            program=[sys.executable, str(fake)], store_factory=lambda credentials: plain.Store({}))

            with mock.patch.object(collect_lane, "collect", collect), fake_boto3(), \
                    mock.patch.dict(os.environ, {"FAKE_SAID": str(said)}):
                result = module.defs.resolve_job_def(f"{job_id}_rollback").execute_in_process(
                    run_config={"ops": {f"{job_id}_roll_back": {"config": {**config, "reason": "a bad bake"}}}},
                    raise_on_error=False, instance=instance)
            return result, json.loads(said.read_text(encoding="utf-8")) if said.exists() else None

    def test_a_rollback_runs_the_lane_s_command_and_records_nothing_as_built(self):
        prefix = "FOUNDATION_PLATFORM_PARCEL_ENERGY_BY_PNU_SERVING"
        given = {f"{prefix}_CONFIRM_PUBLISH": "true", f"{prefix}_OUTPUT_STORAGE_DRIVER": "s3",
                 f"{prefix}_ROLLBACK_REASON": "a bad bake"}
        # Its ready check failed is what its waiting tick asks for: a held lane then says it is held, a released one
        # bakes, though no input changed. A dry run moved nothing and asks for nothing.
        ready = dagster.AssetCheckKey(dagster.AssetKey(["collect", "by_pnu_parcel_energy_bake"]), "ready")
        for config, expected in (
                ({"to": "previous"}, {f"{prefix}_ROLLBACK_DRY_RUN": "true", f"{prefix}_ROLLBACK_TO_PREVIOUS_PACK_STATE": "true"}),
                ({"to": "a/key.json", "dry_run": False}, {f"{prefix}_ROLLBACK_DRY_RUN": "false", f"{prefix}_ROLLBACK_TO_MANIFEST_KEY": "a/key.json"}),
                ({"to": "release", "dry_run": False}, {f"{prefix}_ROLLBACK_DRY_RUN": "false", f"{prefix}_ROLLBACK_RELEASE": "true"})):
            instance = dagster.DagsterInstance.ephemeral()
            result, said = self.roll_back(config, instance)
            self.assertTrue(result.success, config)
            self.assertEqual(said, [["rollback-parcel-energy-by-pnu-section-packs"], {**given, **expected}])
            self.assertEqual((self.materializations(result), self.checks(result)), ({}, {}))
            asked = instance.event_log_storage.get_latest_asset_check_execution_by_key([ready]).get(ready)
            self.assertEqual(asked is None, config.get("dry_run", True), config)
            self.assertTrue(asked is None or not asked.event.dagster_event.event_specific_data.passed)
        result, said = self.roll_back({"to": "previous", "dry_run": False})
        self.assertEqual((result.success, said), (False, None), "a rollback that writes names its key")

    def test_the_edition_file_is_written_by_hand_and_the_lane_then_says_it_is_held_or_let_go(self):
        prefix, job_id = "FOUNDATION_PLATFORM_BY_PNU_BAKE", "by_pnu_parcel_bake"
        ready = dagster.AssetCheckKey(dagster.AssetKey(["collect", job_id]), "ready")
        for to, dry_run, asks in (("previous_edition", True, False), ("209912-123", False, True), ("release_edition", True, False),
                                  ("release_edition", False, True), ("first_edition", False, False)):
            instance = dagster.DagsterInstance.ephemeral()
            result, said = self.roll_back({"to": to, "dry_run": dry_run}, instance, job_id)
            self.assertTrue(result.success, to)
            self.assertEqual(said, [["switch-parcel-edition"], {f"{prefix}_EDITION_TO": to, f"{prefix}_EDITION_DRY_RUN": str(dry_run).lower()}])
            asked = instance.event_log_storage.get_latest_asset_check_execution_by_key([ready]).get(ready)
            self.assertEqual(asked is not None, asks, to)

    def test_every_by_pnu_bake_has_a_rollback_that_only_a_person_starts(self):
        module, collect_lane = collectors().load()
        repository = module.defs.get_repository_def()
        lanes = collect_lane.contract()["collect"]["lanes"]
        expected = {f"{job_id}_rollback" for job_id, lane in lanes.items() if lane["command"] == collect_lane.BAKE_COMMAND}
        self.assertEqual({name for name in repository.job_names if name.endswith("_rollback")}, expected)
        self.assertTrue(expected)
        started = {name for sensor in repository.sensor_defs for name in ([target.job_name for target in sensor.targets])}
        started |= {schedule.job_name for schedule in repository.schedule_defs}
        self.assertEqual(started & expected, set())

    def test_a_command_that_exits_non_zero_fails_after_saving_its_state(self):
        result, store = self.run_lane("changed", exit_code=3)
        self.assertFalse(result.success)
        self.assertEqual({name: check.passed for name, check in self.checks(result).items()},
                         {"ready": True, "collected": False})
        self.assertEqual(self.materializations(result), {}, "a failed run materializes nothing")
        self.assertEqual(len(store.puts), 1)

    def test_a_cut_step_is_retried_in_its_run_and_a_stopped_one_is_not(self):
        # A step the platform cut (a catalog 503, a table not made yet; here the
        # command exits 1) starts again in the same run after the lanes' one retry's wait (here none), from the state
        # the cut attempt saved. One a rule stopped (a provider's block, every planned API parked) reports `stopped`
        # and raises a Failure that allows no retry: a retry would only meet the stop again.
        cut, cut_store = self.run_lane("changed", exit_code=1, step_retry=collectors().RETRY_AT_ONCE)
        self.assertFalse(cut.success)
        self.assertEqual(collectors().attempts(cut), 2)
        self.assertEqual(len(cut_store.puts), 1, "the cut attempt saved its state; the retry starts from it "
                         "(test_a_retry_reads_the_state_the_failed_run_saved)")
        stopped, _ = self.run_lane("stopped", step_retry=collectors().RETRY_AT_ONCE)
        self.assertFalse(stopped.success)
        self.assertEqual(collectors().attempts(stopped), 1)

    def test_a_failed_run_starts_again_unless_its_step_failed_deterministically(self):
        # dagster.yaml run_retries (SSOT item 23, 2026-12-16): a run whose worker died (a Spot reclaim, a lost task) or
        # whose step failed past its in-run attempts in a way a later run may pass (an outage: the NAT's of 04:52Z cut 15
        # tile partitions) starts again with no person; a step that failed deterministically (a rule's stop) tagged its
        # run (collect_lane.no_run_retry), and Dagster starts that run again only if its worker died.
        import yaml
        from dagster._core.events import RunFailureReason
        from dagster._core.execution.retries import auto_reexecution_should_retry_run
        from dagster._core.test_utils import instance_for_test

        settings = yaml.safe_load((AWS.parent / "deploy" / "dagster.yaml").read_text(encoding="utf-8"))["run_retries"]
        self.assertTrue(settings["enabled"] and settings["retry_on_asset_or_op_failure"])
        _, collect_lane = collectors().load()
        platform = collect_lane.contract()
        tags = collect_lane.run_tags(platform, self.JOB, platform["collect"]["lanes"][self.JOB])
        with instance_for_test(overrides={"run_retries": settings}) as instance:
            cut, _ = self.run_lane("changed", exit_code=1, instance=instance)
            stopped, _ = self.run_lane("stopped", instance=instance)

            def retried(result, reason=RunFailureReason.STEP_FAILURE):
                run = instance.get_run_by_id(result.run_id)
                return auto_reexecution_should_retry_run(instance, run.with_tags({**run.tags, **tags}), reason)

            self.assertFalse(cut.success or stopped.success)
            self.assertTrue(retried(cut), "a collector's exit 1 may pass in a later run")
            self.assertFalse(retried(stopped), "a rule's stop meets the rule again")
            self.assertTrue(retried(stopped, RunFailureReason.UNEXPECTED_TERMINATION), "a dead worker is the platform's")

    def test_every_lane_step_carries_the_lanes_one_retry(self):
        # One RetryPolicy, declared once in the contract (collect.step_retry) and given by the lane factory to every
        # lane's step and its files' step: waits growing exponentially with jitter, about 1, 3, 7 and 15 minutes.
        _, collect_lane = collectors().load()
        platform = collect_lane.contract()
        retry = platform["collect"]["step_retry"]
        module, _ = collectors().load(step_retry=retry)
        want = dagster.RetryPolicy(max_retries=retry["max_retries"], delay=retry["delay_seconds"],
                                   backoff=dagster.Backoff[retry["backoff"]], jitter=dagster.Jitter[retry["jitter"]])
        names = {*platform["collect"]["lanes"], *(f"{job}_files" for job in platform["collect"]["lanes"])}
        steps = {definition.node_def.name: definition.node_def.retry_policy for definition in module.defs.assets
                 if getattr(definition, "node_def", None) and definition.node_def.name in names}
        self.assertIn(self.JOB, steps)
        self.assertEqual(steps, dict.fromkeys(steps, want))
        plain = dagster.RetryPolicy(max_retries=want.max_retries, delay=want.delay, backoff=want.backoff)
        self.assertEqual([plain.calculate_delay(n) for n in range(1, want.max_retries + 1)], [60, 180, 420, 900],
                         "about 26 minutes in all, before jitter")

    def test_a_retry_reads_the_state_the_failed_run_saved(self):
        # The retry resumes, it does not redo what landed: it starts from the state object the cut run saved.
        instance = dagster.DagsterInstance.ephemeral()
        cut, store = self.run_lane("changed", exit_code=1, instance=instance)
        (saved,) = store.puts
        retry, _ = self.run_lane("unchanged", instance=instance, store=store)
        self.assertTrue(retry.success)
        self.assertEqual(self.checks(retry)["collected"].metadata["state_read"].value, saved)

    def test_a_command_that_reports_nothing_counts_as_changed_as_on_the_host(self):
        result, _ = self.run_lane("silent")
        self.assertTrue(result.success)
        self.assertEqual({name: check.passed for name, check in self.checks(result).items()},
                         {"ready": True, "collected": True})
        self.assertIn(f"collect/{self.JOB}", self.materializations(result))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TableVersion(unittest.TestCase):
    """A table is at the snapshot the publisher recorded of it once its contract step publishes the rows; until then, and
    when the run did not commit it, it keeps its version."""

    JOB = "legal_dong_code_current"
    KEY = "iceberg/silver/legal_dong_code_current"
    run_lane, versions = UnderPipes.run_lane, UnderPipes.versions

    def run_table_lane(self, instance, snapshots=None):
        result, _ = self.run_lane("changed" if snapshots else "unchanged", instance=instance,
                                  catalog=catalog_client(self.JOB), snapshots=snapshots)
        self.assertTrue(result.success)
        return self.versions(result)[self.KEY]

    def publish(self, instance):
        """What the contract step records of the table once its rows are what readers read."""
        from foundation_dagster import lanes

        load = instance.get_latest_materialization_event(dagster.AssetKey(self.KEY.split("/")))
        published = lanes.published_materialization(load, None)
        instance.report_runless_asset_event(published)
        return published.tags["dagster/data_version"]

    def test_a_table_is_at_its_snapshot_once_published_and_an_uncommitted_one_keeps_its_version(self):
        instance = dagster.DagsterInstance.ephemeral()
        self.run_table_lane(instance, {self.KEY: "101"})
        self.assertEqual(self.publish(instance), "101", "its rows' snapshot, not the run's id")
        self.assertEqual(self.run_table_lane(instance), "101", "a run that committed nothing of it starts nothing")
        self.assertEqual(self.run_table_lane(instance, {self.KEY: "102"}), "101", "its rows wait on a candidate")
        self.assertEqual(self.publish(instance), "102")


# A lane's own task as its container runs it: the real task_lane.main under the bootstrap variables Dagster gave it, its
# collect_lane.collect only launching the publisher above.
OWN_TASK = """
import os, sys
from unittest import mock

sys.modules["boto3"] = mock.MagicMock()
from foundation_dagster import collect_lane, task_lane


def collect(job_id, run_id, *_clients, files, task):
    report = _clients[-1]([sys.executable, os.environ["FAKE_PUBLISHER"]], {})
    if report.failed:
        raise collect_lane.RunFailed(report.failed, report)
    if report.waiting:
        raise collect_lane.NotReady(report.waiting, report)
    return {"outcome": report.outcome, "seconds": 1.0, "state_read": None, "state_written": None, "report": report}


collect_lane.collect = collect
task_lane.main(["task_lane.py", *sys.argv[1:]])
"""


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class InATaskOfItsOwn(unittest.TestCase):
    """What a command reports from a task of its lane's own (task_lane.py) is the step's result as one launched in the
    run is: without the snapshot of the table it committed, its contract step judged nothing and published nothing, and
    the run succeeded with its rows on a branch no reader reads."""

    JOB, TABLE = "complex_document_facts", "gold.industrial_complex_document_fact"
    KEY = "iceberg/gold/industrial_complex_document_fact"

    def run_lane(self, word, snapshots=None, exit_code=0):
        import subprocess

        from dagster import PipesEnvContextInjector, PipesTempFileMessageReader, open_pipes_session
        from dagster._core.pipes.client import PipesClientCompletedInvocation

        started = []

        class Ecs:
            """Dagster's PipesECSClient, its container a process here."""
            def __init__(self, **_):
                pass

            def run(self, *, context, extras, pipes_container_name, run_task_params):
                [override] = run_task_params["overrides"]["containerOverrides"]
                started.append(override)
                with open_pipes_session(context=context, message_reader=PipesTempFileMessageReader(), extras=extras,
                                        context_injector=PipesEnvContextInjector()) as session:
                    subprocess.run([sys.executable, str(task), *override["command"][2:]], check=True, env={
                        **os.environ, "PYTHONPATH": str(AWS.parent), "FAKE_PUBLISHER": str(fake), "FAKE_WORD": word,
                        "FAKE_EXIT": str(exit_code), "FAKE_SNAPSHOTS": json.dumps(snapshots or {}), "FAKE_PREFIX": "FAKE",
                        "FAKE_STATE_DIR": scratch, **{each["name"]: each["value"] for each in override["environment"]},
                        **session.get_bootstrap_env_vars()})
                return PipesClientCompletedInvocation(session)

        module, collect_lane = collectors().load()
        pipes = mock.Mock(PipesECSClient=Ecs, PipesCloudWatchMessageReader=mock.Mock())
        instance = dagster.DagsterInstance.ephemeral()
        with tempfile.TemporaryDirectory() as scratch:
            fake, task = pathlib.Path(scratch) / "publisher.py", pathlib.Path(scratch) / "own_task.py"
            fake.write_text(PIPES_PUBLISHER, encoding="utf-8")
            task.write_text(OWN_TASK, encoding="utf-8")
            with fake_module("dagster_aws.pipes", pipes), \
                    mock.patch.object(collect_lane, "child_task_kwargs", return_value={}):
                result, _, calls = collectors().ran_through_its_contract(self.JOB, None, instance=instance)
        return result, calls, instance, started, module

    def test_the_table_it_committed_is_judged_and_published(self):
        result, calls, instance, [override], module = self.run_lane("changed", {self.KEY: "101"})
        self.assertTrue(result.success)
        candidate = f"{self.TABLE}=candidate-{result.run_id}"
        self.assertEqual(calls, [("judged", candidate), ("published", candidate)])
        event = instance.get_latest_materialization_event(module.table_key(self.TABLE))
        self.assertEqual(module.version_of(event), "101")
        self.assertIn({"name": "FOUNDATION_PLATFORM_LAKEHOUSE_CANDIDATE_BRANCHES", "value": candidate},
                      override["environment"])

    def test_a_run_that_committed_nothing_publishes_nothing(self):
        result, calls, *_ = self.run_lane("unchanged")
        self.assertTrue(result.success)
        self.assertEqual(calls, [("discarded", f"{self.TABLE}=candidate-{result.run_id}"), ("judged", None)], "what readers read")

    def test_a_command_not_ready_and_a_failed_one_say_so(self):
        result, calls, *_ = self.run_lane("not-ready")
        self.assertFalse({event.asset_check_evaluation_data.passed for event in result.all_events
                          if event.event_type_value == "ASSET_CHECK_EVALUATION"
                          and event.asset_check_evaluation_data.check_name == "ready"} - {False})
        self.assertEqual([step for step, _ in calls], ["discarded", "judged"])
        result, calls, *_ = self.run_lane("changed", {self.KEY: "101"}, exit_code=3)
        self.assertFalse(result.success)
        self.assertEqual(calls, [])

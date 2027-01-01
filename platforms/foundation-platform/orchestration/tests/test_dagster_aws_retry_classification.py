"""Which failed lane steps Dagster's RetryPolicy runs again (collect_lane.retried_in_run, step_failure; W145).

Coordinator 2026-12-15 (roadmap §12): one policy retried every failure, a deterministic one too (2026-12-10..11: a
failed bake run five times, about 51 minutes each). A failure is classified in one place, collect_lane, and every
Failure an AWS step raises says whether a retry can help.
"""
from __future__ import annotations

import ast
import datetime
import json
import pathlib
import sys
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
AWS = PLATFORM / "orchestration" / "foundation_dagster"
sys.path.insert(0, str(PLATFORM / "orchestration" / "tests"))


class EveryFailureSaysWhetherARetryHelps(unittest.TestCase):
    def test_no_step_raises_a_failure_without_its_retry_class(self):
        # A bare Failure is retried by default, the incident of 2026-12-10..11; collect_lane's two helpers classify.
        bare = []
        for path in sorted(AWS.glob("*.py")):
            for node in ast.walk(ast.parse(path.read_text(encoding="utf-8"))):
                if (isinstance(node, ast.Call) and getattr(node.func, "id", getattr(node.func, "attr", None)) == "Failure"
                        and not any(keyword.arg == "allow_retries" for keyword in node.keywords)):
                    bare.append(f"{path.name}:{node.lineno}")
        self.assertEqual(bare, [], "raise collect_lane.step_failure or deterministic_failure, or say allow_retries")


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class WhatIsMetAgain(unittest.TestCase):
    def test_a_load_its_inputs_refuse_is_asked_for_by_a_change_and_by_no_tick(self):
        # Coordinator 2026-12-22: the same code and data fail the same way, so no tick asks again; but a lane is never
        # left stopped once either is fixed. 65: the command refused; -9: killed for memory.
        import test_dagster_aws_collectors as collectors

        # The collectors' own stand-ins for a release, a run's end and a tick.
        lanes = collectors.TheConditionStartsIt("ask")
        lanes.setUp()
        self.addCleanup(lanes.doCleanups)
        for code in (65, -9):
            (first, collect_lane), (second, _) = lanes.released("release-1", "release-2")
            job, state = "industrial_land_sale_notice_silver", {"instance": dagster.DagsterInstance.ephemeral()}
            keys = first.lane_keys(job, {"started_by": "inputs"}, collect_lane.lakekeeper_declaration())
            asset = next(definition for definition in first.defs.assets if getattr(definition, "node_def", None)
                         and definition.node_def.name == job)
            upstream = sorted(asset.asset_deps[keys[0]], key=dagster.AssetKey.to_user_string)[0]
            for outcome in ("changed", code):
                lanes.end_run(first, collect_lane, job, outcome, state["instance"])
            self.assertEqual([lanes.ask(state, first, [job], minute) for minute in (1, 16, 31)], [{}, {}, {}], "the ticks")
            state["instance"].report_runless_asset_event(dagster.AssetMaterialization(
                asset_key=upstream, tags={"dagster/data_version": f"fixed-{code}"}))
            self.assertEqual(lanes.ask(state, first, [job], 32), {}, "an input moved, and its turn is at night")
            turn, again, later = (collectors.night(first, job) + datetime.timedelta(minutes=minutes) for minutes in (1, 16, 17))
            self.assertEqual(set(lanes.tick(state, first, [job], turn)), {job}, "its turn")
            lanes.end_run(first, collect_lane, job, code, state["instance"])
            self.assertEqual(lanes.tick(state, first, [job], again), {}, "refused again")
            self.assertEqual(set(lanes.tick(state, second, [job], later)), {job}, "a new release")


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheOneClassification(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_dagster_aws_collectors import load

        _, cls.collect_lane = load()

    def report(self, code):
        return self.collect_lane.Report(failed=f"exit {code}", code=code)

    def test_an_oom_kill_is_not_retried_at_the_same_size(self):
        for code in (-9, 137):
            self.assertFalse(self.collect_lane.retried_in_run(False, self.report(code)), code)
        # A lost worker's SIGTERM and a step that never ran are the platform's: retried.
        self.assertTrue(self.collect_lane.retried_in_run(True, self.report(-15)))
        self.assertTrue(self.collect_lane.retried_in_run(True, None))
        self.assertFalse(self.collect_lane.retried_in_run(False, self.report(self.collect_lane.REFUSED_EXIT)))

    def failure(self, make, *args, run_tags=(), **kwargs):
        """The Failure `make` returns and the run tags it set (a stand-in for the step's context)."""
        context = mock.Mock()
        context.run.tags = dict(run_tags)
        context.run.run_id = "run-1"
        failure = make(context, *args, **kwargs)
        tags = {}
        for call in context.instance.add_run_tags.call_args_list:
            self.assertEqual(call.args[0], "run-1")
            tags.update(call.args[1])
        return failure, tags

    def test_a_step_failure_carries_the_classification(self):
        # SSOT item 23: what is not retried in its run is not retried as a run either (dagster.yaml run_retries
        # retry_on_asset_or_op_failure; Dagster's run retry reads only its run tag, never the step's allow_retries).
        failed = self.collect_lane.RunFailed("boom", self.report(1))
        oom = self.collect_lane.RunFailed("killed", self.report(-9))
        cases = [
            ((self.collect_lane.step_failure, "lane", "export", failed), {"load": False}, True),
            ((self.collect_lane.step_failure, "lane", "commit", failed), {"load": True}, False),
            ((self.collect_lane.step_failure, "lane", "export", oom), {"load": False}, False),
            ((self.collect_lane.deterministic_failure, "reported another edition"), {}, False),
        ]
        for (make, *args), kwargs, passing in cases:
            with self.subTest(args=args, kwargs=kwargs):
                failure, tags = self.failure(make, *args, **kwargs)
                self.assertEqual(failure.allow_retries, passing)
                self.assertEqual(tags, {} if passing else self.collect_lane.NO_RUN_RETRY)

    def test_a_step_short_of_its_task_says_of_what_and_its_run_s_retry_has_twice_that(self):
        from foundation_dagster import run_sizes

        small = run_sizes.own_tags({"cpu": 256, "memory": 1024, "ephemeral_storage_gib": 21})
        largest = run_sizes.own_tags(run_sizes.LARGEST)
        started = {**small, run_sizes.TASK_SIZE_TAG: json.dumps({**run_sizes.LARGEST, "ephemeral_storage_gib": 50})}
        for code, in_task, had, left in (
                (137, False, small, {run_sizes.SHORT_TAG: "memory"}),
                (73, False, small, {run_sizes.SHORT_TAG: "ephemeral_storage_gib"}),
                (137, False, largest, self.collect_lane.NO_RUN_RETRY),
                (73, True, started, {run_sizes.TASK_SHORT_TAG: "ephemeral_storage_gib"}),
                (137, True, started, self.collect_lane.NO_RUN_RETRY)):
            for load in (True, False):
                with self.subTest(code=code, in_task=in_task, load=load):
                    error = self.collect_lane.RunFailed("boom", self.report(code)._replace(in_task=in_task))
                    failure, tags = self.failure(self.collect_lane.step_failure, "lane", "commit", error, load=load, run_tags=had)
                    self.assertFalse(failure.allow_retries, "the same task meets the same limit")
                    self.assertEqual(tags, left)

    def test_a_lane_short_of_memory_runs_again_until_its_task_is_the_largest(self):
        from test_dagster_aws_collectors import RETRY_AT_ONCE, WhatARunReports
        from foundation_dagster import run_sizes

        def killed(*args, **kwargs):
            raise self.collect_lane.RunFailed("boom", self.report(137))

        lane = WhatARunReports()
        lane.JOB = "industrial_land_sale_notice_silver"
        with dagster.instance_for_test(overrides={"run_retries": {"enabled": True, "max_retries": 2}}) as instance:
            for size, again, short in ((run_sizes.FIRST, True, "memory"), (run_sizes.LARGEST, False, None)):
                result, _ = lane.run_lane(killed, instance=instance, step_retry=RETRY_AT_ONCE, tags=run_sizes.own_tags(size))
                tags = instance.get_run_by_id(result.run_id).tags
                self.assertEqual((tags["dagster/will_retry"], tags.get(run_sizes.SHORT_TAG)), (str(again).lower(), short))
                self.assertEqual(lane.checks(result)["not_stopped"], again, "a lane at the largest waits for a change")

    def test_a_load_of_the_approved_plan_is_left_to_dagster_s_run_retries(self):
        # The plan asks for each lane once and failed_again is stopped meanwhile (approved_rebuilds.py): one passing
        # refusal of the catalog (exit 1) would end the lane and every lane that waits for it.
        plan = {self.collect_lane.PLAN_TAG: "lane@0"}
        for code, tags, passing in ((1, plan, True), (1, {}, False), (137, plan, False),
                                    (self.collect_lane.REFUSED_EXIT, plan, False)):
            with self.subTest(code=code, tags=tags):
                failure, set_tags = self.failure(self.collect_lane.step_failure, "lane", "commit",
                                                 self.collect_lane.RunFailed("boom", self.report(code)), load=True, run_tags=tags)
                self.assertFalse(failure.allow_retries)
                self.assertEqual(set_tags, {} if passing else self.collect_lane.NO_RUN_RETRY)
        _, set_tags = self.failure(self.collect_lane.deterministic_failure, "reported another edition", run_tags=plan)
        self.assertEqual(set_tags, self.collect_lane.NO_RUN_RETRY)

    def test_the_run_of_a_failed_lane_of_the_plan_is_retried(self):
        from test_dagster_aws_collectors import RETRY_AT_ONCE, WhatARunReports

        def failed(*args, **kwargs):
            raise self.collect_lane.RunFailed("boom", self.report(1))

        lane = WhatARunReports()
        lane.JOB = "industrial_land_sale_notice_silver"
        with dagster.instance_for_test(overrides={"run_retries": {"enabled": True, "max_retries": 2}}) as instance:
            result, _ = lane.run_lane(failed, instance=instance, step_retry=RETRY_AT_ONCE,
                                      tags={self.collect_lane.PLAN_TAG: "lane@0"})
            self.assertEqual(instance.get_run_by_id(result.run_id).tags["dagster/will_retry"], "true")

    def test_a_run_stopped_at_its_approved_cost_is_not_run_again(self):
        from dagster import DagsterRunStatus, Failure
        from dagster._core.storage.tags import MAX_RUNTIME_SECONDS_TAG, RETRY_NUMBER_TAG
        from dagster._core.test_utils import create_run_for_test
        from foundation_dagster import code_change

        ceiling = {MAX_RUNTIME_SECONDS_TAG: "3600"}
        with dagster.instance_for_test(overrides={"run_retries": {"enabled": True, "max_retries": 2}}) as instance:
            # What run monitoring does at the ceiling: the run fails with no reason, and Dagster retries it although the
            # tag that keeps its run retries off a failed step is set.
            stopped = create_run_for_test(instance, status=DagsterRunStatus.STARTED,
                                          tags={**ceiling, **self.collect_lane.NO_RUN_RETRY})
            instance.report_run_failed(stopped, "Exceeded maximum runtime of 3600 seconds.")
            self.assertEqual(instance.get_run_by_id(stopped.run_id).tags["dagster/will_retry"], "true")
        for ran, had, tags, ends in ((3601, ceiling, {RETRY_NUMBER_TAG: "1"}, True),  # stopped at its cost
                                     (3000, ceiling, {RETRY_NUMBER_TAG: "1"}, False),  # its worker was lost before
                                     (3601, ceiling, {}, False),  # a person's re-execution
                                     (3601, {}, {RETRY_NUMBER_TAG: "1"}, False)):  # no approved cost
            with self.subTest(ran=ran, had=had, tags=tags):
                context = mock.Mock()
                context.run.tags = tags
                context.instance.get_run_record_by_id.return_value = mock.Mock(
                    start_time=100.0, end_time=100.0 + ran, dagster_run=mock.Mock(tags=had))
                if not ends:
                    code_change.refuse_past_cost(context)
                    continue
                with self.assertRaises(Failure):
                    code_change.refuse_past_cost(context)
                self.assertEqual(context.instance.add_run_tags.call_args.args[1], self.collect_lane.NO_RUN_RETRY)

    def test_the_run_tag_is_the_one_dagster_reads(self):
        from dagster._core.storage.tags import RETRY_ON_ASSET_OR_OP_FAILURE_TAG

        self.assertEqual(self.collect_lane.NO_RUN_RETRY, {RETRY_ON_ASSET_OR_OP_FAILURE_TAG: "false"})


if __name__ == "__main__":
    unittest.main()

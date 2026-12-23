"""The owner's approved rebuilds (orchestration/foundation_dagster/approved_rebuilds.py, coordinator 2026-12-19): each lane of
the plan is asked for once, after the lanes of the plan it reads, so the runs are the lanes (and a lane cut into 시도,
its 시도)."""

from __future__ import annotations

import unittest
from types import SimpleNamespace
from unittest import mock

import test_dagster_aws_collectors as collectors  # noqa: E402

dagster = collectors.dagster
try:
    from foundation_dagster import approved_rebuilds
except ImportError:  # pragma: no cover - CI installs Dagster
    approved_rebuilds = None

# a and b approved; c reads both (a diamond through b too); d reads c; e is a collector reading a (not in the plan).
UPSTREAM = {"b": {"a"}, "c": {"a", "b"}, "d": {"c"}, "e": {"a"}}
LOADS = {"a", "b", "c", "d"}
JOBS = {lane: f"{lane}_job" for lane in LOADS}


class Instance:
    """The runs of the plan, each an hour long and succeeded, as Dagster's instance answers the one read a tick."""

    def __init__(self, *succeeded):
        self.succeeded, self.reads = succeeded, 0

    def get_run_records(self, filters):
        self.reads += 1
        keys = filters.tags[approved_rebuilds.PLAN_TAG]
        return [SimpleNamespace(dagster_run=SimpleNamespace(tags=tags, status=dagster.DagsterRunStatus.SUCCESS),
                                start_time=1000.0, end_time=4600.0)
                for tags in self.succeeded if tags[approved_rebuilds.PLAN_TAG] in keys]


@unittest.skipIf(approved_rebuilds is None, "Dagster is not installed here")
class EachLaneOnce(unittest.TestCase):
    def setUp(self):
        self.rebuilds = approved_rebuilds
        self.plan = approved_rebuilds.keys({"a": "v1", "b": "v2"}, UPSTREAM, LOADS)

    def asked(self, instance, partitions=None):
        return [(request.job_name, request.run_key.split("@")[0], request.partition_key) for request in
                self.rebuilds.requests(self.rebuilds.owed(self.rebuilds.started(instance, self.plan), self.plan,
                                                          partitions or {}), self.plan, UPSTREAM, JOBS)]

    def done(self, lane, partition=None):
        tags = {self.rebuilds.PLAN_TAG: self.plan[lane]}
        return {**tags, self.rebuilds.PARTITION_TAG: partition} if partition else tags

    def test_the_plan_is_the_loads_below_an_approval_and_a_key_names_the_approvals_above_it(self):
        self.assertEqual(set(self.plan), LOADS)
        again = self.rebuilds.keys({"a": "v1", "b": "v2"}, UPSTREAM, LOADS)
        self.assertEqual(self.plan, again, "a tick sees the same keys, so Dagster asks once")
        later = self.rebuilds.keys({"a": "v1", "b": "v3"}, UPSTREAM, LOADS)
        self.assertEqual(later["a"], self.plan["a"], "an approval below a lane does not ask it again")
        self.assertNotEqual(later["d"], self.plan["d"])

    def test_a_lane_is_asked_for_once_every_lane_of_the_plan_it_reads_has_succeeded(self):
        instance = Instance()
        self.assertEqual(self.asked(instance), [("a_job", "a", None)])
        self.assertEqual(instance.reads, 1, "one read of the runs a tick")
        self.assertEqual(self.asked(Instance(self.done("a"))), [("b_job", "b", None)])
        self.assertEqual(self.asked(Instance(self.done("a"), self.done("b"))), [("c_job", "c", None)])
        everything = Instance(*(self.done(lane) for lane in LOADS))
        self.assertEqual(self.asked(everything), [])

    def test_the_runs_are_the_lanes_and_a_lane_cut_into_sido_runs_once_a_sido(self):
        partitions = {"c": ["11", "26"]}
        asked, succeeded = [], []
        for _ in range(10):
            tick = self.asked(Instance(*succeeded), partitions)
            asked += tick
            succeeded += [self.done(lane, partition) for _, lane, partition in tick]
        self.assertEqual(sorted(asked), [("a_job", "a", None), ("b_job", "b", None), ("c_job", "c", "11"),
                                         ("c_job", "c", "26"), ("d_job", "d", None)])
        # d waits for both 시도 of c, and only the 시도 left is asked for.
        self.assertEqual(self.asked(Instance(self.done("a"), self.done("b"), self.done("c", "11")), partitions),
                         [("c_job", "c", "26")])

    def test_a_plan_past_its_stop_asks_for_nothing_more_and_says_it_once(self):
        plan, sent = self.plan, []
        hourly = dict.fromkeys(LOADS, 2.0)
        run = lambda lane, status, end: SimpleNamespace(  # noqa: E731
            dagster_run=SimpleNamespace(tags=self.done(lane), status=status), start_time=0.0, end_time=end)
        status = dagster.DagsterRunStatus
        # A failed run cost its hours too, and one under way costs until now; one still queued costs nothing.
        records = [run("a", status.FAILURE, 3600.0), run("a", status.SUCCESS, 3600.0), run("b", status.STARTED, None)]
        queued = SimpleNamespace(dagster_run=SimpleNamespace(tags=self.done("c"), status=status.QUEUED), start_time=None,
                                 end_time=None)
        self.assertEqual(self.rebuilds.spent([*records, queued], plan, hourly, 7200.0), 8.0)

        @dagster.op
        def nothing():
            pass

        jobs = {lane: dagster.GraphDefinition(name=name, node_defs=[nothing]).to_job() for lane, name in JOBS.items()}

        def tick(stop_usd, cursor=None):
            ask = self.rebuilds.definition(plan, UPSTREAM, {}, jobs, hourly, stop_usd, 60,
                                           dagster.DefaultSensorStatus.RUNNING)
            with dagster.build_sensor_context(instance=dagster.DagsterInstance.ephemeral(), cursor=cursor) as context, \
                    mock.patch.object(self.rebuilds, "started", return_value=[records[1]]), \
                    mock.patch.object(self.rebuilds.alerts, "publish", sent.append):
                return ask.evaluate_tick(context)

        self.assertEqual([request.job_name for request in tick(2.5).run_requests], ["b_job"])
        stopped = tick(2.0)
        self.assertEqual((stopped.run_requests, len(sent)), ([], 1))
        self.assertIn("b, c, d", stopped.skip_message)
        self.assertEqual((tick(2.0, stopped.cursor).run_requests, len(sent)), ([], 1), "said once")
        self.assertEqual(len(tick(3.0, stopped.cursor).run_requests), 1, "a raised stop resumes the plan")


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class InTheCodeLocation(unittest.TestCase):
    def test_the_approved_rebuilds_sensor_is_defined_only_while_an_approval_names_a_load_s_code_version(self):
        # Coordinator 2026-12-19: the January run asks each approved load and each load below it once (approved_rebuilds).
        module, collect_lane = collectors.load()
        names = {sensor.name for sensor in module.defs.get_repository_def().sensor_defs}
        self.assertNotIn(module.approved_rebuilds.SENSOR, names, "no approval, no sensor: the deployment's names stay")
        job_id = "industrial_land_sale_notice_silver"
        graph = module.defs.get_repository_def().asset_graph
        version = graph.get(dagster.AssetKey(["iceberg", "silver", "industrial_land_sale_notice_attachment"])).code_version
        real = collect_lane.contract

        def approving():
            platform = real()
            for lane in collectors.switched(collect_lane, platform["collect"]["lanes"]).values():
                lane.pop("paused", None)
            platform["collect"]["step_retry"] = collectors.ONE_ATTEMPT
            platform["dagster"]["automation"]["paused"] = False
            platform["checks"]["code_changed"]["approved"] = {job_id: {"version": version, "approved": "owner 2027-01",
                                                                         "max_cost_usd": 0.1}}
            return platform

        module, collect_lane = collectors.load(contract=approving)
        ask = module.defs.get_sensor_def(module.approved_rebuilds.SENSOR)
        # It alone starts runs while the approvals are in: a lane's own sensor would run a load again on each input.
        starting = {each.name: each.default_status.value for each in module.defs.get_repository_def().sensor_defs
                    if (each.targets or each.asset_selection is not None) and each.name not in collectors.JOB_SENSORS}
        self.assertEqual({name for name, status in starting.items() if status == "RUNNING"}, {ask.name})
        result = ask.evaluate_tick(dagster.build_sensor_context(instance=dagster.DagsterInstance.ephemeral(),
                                                                definitions=module.defs))
        self.assertEqual([request.job_name for request in result.run_requests], [module.lane_job_name(job_id)])


if __name__ == "__main__":
    unittest.main()

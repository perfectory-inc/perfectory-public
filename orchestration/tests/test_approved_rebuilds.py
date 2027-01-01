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

    def test_a_lane_whose_one_run_builds_every_sido_is_asked_for_them_all_once(self):
        left = self.rebuilds.owed([], self.plan, {})
        [one] = self.rebuilds.requests(left, self.plan, UPSTREAM, JOBS, whole={"a": {"range": "all"}, "b": {"range": "all"}})
        self.assertEqual((one.job_name, one.partition_key, one.tags),
                         ("a_job", None, {self.rebuilds.PLAN_TAG: self.plan["a"], "range": "all"}))

    def test_a_lane_waits_until_its_collection_was_read_to_the_end_under_the_collector_s_code(self):
        key, instance = dagster.AssetKey(["collect", "x_collect"]), dagster.DagsterInstance.ephemeral()

        def ran(code_version, whole):
            """One run of the collector, as lanes.py declares it: a day whose quota was spent warns and materializes."""
            @dagster.asset(key=key, code_version=code_version,
                           check_specs=[dagster.AssetCheckSpec("collected", asset=key)])
            def collector():
                yield dagster.MaterializeResult(check_results=[dagster.AssetCheckResult(
                    check_name="collected", passed=whole, severity=dagster.AssetCheckSeverity.WARN)])

            self.assertTrue(dagster.materialize([collector], instance=instance).success)
            return self.rebuilds.read_whole(instance, "x_collect", "new")

        self.assertFalse(self.rebuilds.read_whole(instance, "x_collect", "new"), "never ran")
        self.assertEqual([ran("old", True), ran("new", False), ran("new", True), ran("new", False)],
                         [False, False, True, False])
        left = {**dict.fromkeys(LOADS, []), "b": [None]}
        self.assertEqual(self.rebuilds.requests(left, self.plan, UPSTREAM, JOBS, {"b"}), [])
        self.assertEqual(len(self.rebuilds.requests(left, self.plan, UPSTREAM, JOBS)), 1)

    def test_a_tile_lane_is_observed_then_baked_prefix_by_prefix_then_merged(self):
        # Coordinator 2026-12-23: the map tiles are the plan's too, so its stop counts them.
        jobs = tuple(SimpleNamespace(name=name) for name in ("t_inputs", "t_prefixes", "t_job"))
        upstream = dict(UPSTREAM)
        named = dict(JOBS)
        for stage, job, waits in self.rebuilds.stages({"t": jobs}, lambda lane: ["d"])["t"]:
            named[stage], upstream[stage] = job.name, waits
        self.plan = self.rebuilds.keys({"a": "v1", "b": "v2"}, upstream, set(named))
        self.assertEqual(set(self.plan), LOADS | {"t_inputs", "t_prefixes", "t"})
        asked, succeeded = [], []
        for _ in range(10):
            left = self.rebuilds.owed(self.rebuilds.started(Instance(*succeeded), self.plan), self.plan,
                                      {"t_prefixes": ["11", "26"]})
            tick = [(request.run_key.split("@")[0], request.job_name, request.partition_key)
                    for request in self.rebuilds.requests(left, self.plan, upstream, named)]
            asked += tick
            succeeded += [self.done(lane, partition) for lane, _, partition in tick]
        self.assertEqual(asked[-5:], [("d", "d_job", None), ("t_inputs", "t_inputs", None), ("t_prefixes", "t_prefixes", "11"),
                                      ("t_prefixes", "t_prefixes", "26"), ("t", "t_job", None)])
        # A listing that found nothing to do leaves only the last stage, which waits for the listing itself.
        for listed, stage in ((False, "t_inputs"), (True, "t")):
            instance = Instance(*(self.done(lane) for lane in LOADS), *([self.done("t_inputs")] if listed else []))
            left = self.rebuilds.owed(self.rebuilds.started(instance, self.plan), self.plan, {"t_prefixes": []})
            self.assertEqual([request.run_key.split("@")[0] for request in
                              self.rebuilds.requests(left, self.plan, upstream, named)], [stage])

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
        job_id = "industrial_land_sale_notice_silver"
        graph = module.defs.get_repository_def().asset_graph
        version = graph.get(dagster.AssetKey(["iceberg", "silver", "industrial_land_sale_notice_attachment"])).code_version
        recipe = graph.get(dagster.AssetKey(["tiles", "parcels", "partitions"])).code_version
        waits = graph.get(dagster.AssetKey(["iceberg", "silver", "real_transaction"])).code_version
        real = collect_lane.contract

        def approving(approvals):
            platform = real()
            for lane in collectors.switched(collect_lane, platform["collect"]["lanes"]).values():
                lane.pop("paused", None)
            platform["collect"]["step_retry"] = collectors.ONE_ATTEMPT
            platform["dagster"]["automation"]["paused"] = False
            platform["checks"]["code_changed"]["approved"] = {
                lane: {"version": approved, "approved": "owner 2027-01", "max_cost_usd": 0.1}
                for lane, approved in approvals.items()}
            return platform

        module, _ = collectors.load(contract=lambda: approving({}))
        names = {sensor.name for sensor in module.defs.get_repository_def().sensor_defs}
        self.assertNotIn(module.approved_rebuilds.SENSOR, names, "no approval, no sensor: the deployment's names stay")

        # A lane of a collection never read to its end waits for it (contract after_whole).
        deals = "rt_molit_real_transaction_silver"
        module, _ = collectors.load(contract=lambda: approving({deals: waits}))
        result = module.defs.get_sensor_def(module.approved_rebuilds.SENSOR).evaluate_tick(
            dagster.build_sensor_context(instance=dagster.DagsterInstance.ephemeral(), definitions=module.defs))
        self.assertEqual(result.run_requests, [])
        self.assertIn(f"{deals} waits for data_go_kr_rtms_collect", result.skip_message)

        # Of the lanes cut into 시도, one is asked for every 시도 in one run and the one that hands on what it read for each.
        cut = {"gold_parcel_factories_versions_build": "parcel_factory",
               "gold_parcel_real_transaction_versions_build": "parcel_real_transaction"}
        approvals = {lane: graph.get(dagster.AssetKey(["iceberg", "gold", table])).code_version
                     for lane, table in cut.items() if graph.has(dagster.AssetKey(["iceberg", "gold", table]))}
        module, collect_lane = collectors.load(contract=lambda: approving(approvals))
        asked = module.defs.get_sensor_def(module.approved_rebuilds.SENSOR).evaluate_tick(
            dagster.build_sensor_context(instance=dagster.DagsterInstance.ephemeral(), definitions=module.defs)).run_requests
        codes = collect_lane.contract()["collect"]["sido_partitions"]["codes"]
        ranges = {request.job_name: (request.partition_key_range.start, request.partition_key_range.end)
                  for request in asked if request.partition_key is None}
        self.assertEqual(ranges, {module.lane_job_name("gold_parcel_factories_versions_build"): (codes[0], codes[-1])})
        self.assertEqual({request.job_name for request in asked if request.partition_key}, {
            module.lane_job_name(lane) for lane in approvals if lane != "gold_parcel_factories_versions_build"})

        module, collect_lane = collectors.load(contract=lambda: approving({job_id: version, "parcel_tile_bake": recipe}))
        ask = module.defs.get_sensor_def(module.approved_rebuilds.SENSOR)
        # It alone builds data while the approvals are in: a lane's own sensor would run a load again on each input.
        starting = {each.name: each.default_status.value for each in module.defs.get_repository_def().sensor_defs
                    if (each.targets or each.asset_selection is not None) and each.name not in collectors.unheld(collect_lane)}
        self.assertEqual({name for name, status in starting.items() if status == "RUNNING"}, {ask.name})
        result = ask.evaluate_tick(dagster.build_sensor_context(instance=dagster.DagsterInstance.ephemeral(),
                                                                definitions=module.defs))
        self.assertEqual({request.job_name for request in result.run_requests},
                         {module.lane_job_name(job_id), "parcel_tile_bake_inputs"})
        # Once the inputs were observed, each prefix the instance knows is a run of its own.
        plan_tag = module.approved_rebuilds.PLAN_TAG
        key = next(request.tags[plan_tag] for request in result.run_requests if "tile" in request.job_name)
        instance = dagster.DagsterInstance.ephemeral()
        # The daemon gives a tick its instance's partitions; build_sensor_context does not.
        with dagster.partition_loading_context(dynamic_partitions_store=instance):
            instance.add_dynamic_partitions("parcel_tile_bake_prefixes", ["11", "26"])
            instance.add_run(dagster.DagsterRun(job_name="parcel_tile_bake_inputs", tags={plan_tag: key},
                                                status=dagster.DagsterRunStatus.SUCCESS))
            result = ask.evaluate_tick(dagster.build_sensor_context(instance=instance, definitions=module.defs))
        self.assertEqual({(request.job_name, request.partition_key) for request in result.run_requests},
                         {(module.lane_job_name(job_id), None), ("parcel_tile_bake_prefixes", "11"),
                          ("parcel_tile_bake_prefixes", "26")})

    def test_an_approved_lane_by_edition_lists_exports_and_then_commits(self):
        module, collect_lane = collectors.load()
        job_id = "silver_refresh_real_estate_broker_office"
        graph = module.defs.get_repository_def().asset_graph
        version = graph.get(dagster.AssetKey(["iceberg", "silver", "real_estate_broker_office"])).code_version
        real = collect_lane.contract

        def approving():
            platform = real()
            platform["checks"]["code_changed"]["approved"] = {
                job_id: {"version": version, "approved": "owner 2099-01", "max_cost_usd": 0.1}}
            return platform

        module, collect_lane = collectors.load(contract=approving)
        edition_lane, plan_tag = module.edition_lane, module.approved_rebuilds.PLAN_TAG
        lane = collect_lane.contract()["collect"]["lanes"][job_id]
        exports_at = module.lane_code_version(job_id, lane, collect_lane.lakekeeper_declaration())
        ask = module.defs.get_sensor_def(module.approved_rebuilds.SENSOR)
        instance = dagster.DagsterInstance.ephemeral()

        def tick():
            with dagster.partition_loading_context(dynamic_partitions_store=instance):
                requests = ask.evaluate_tick(dagster.build_sensor_context(instance=instance, definitions=module.defs)).run_requests
            for request in requests:
                tags = {plan_tag: request.tags[plan_tag],
                        **({"dagster/partition": request.partition_key} if request.partition_key else {})}
                instance.add_run(dagster.DagsterRun(job_name=request.job_name, tags=tags,
                                                    status=dagster.DagsterRunStatus.SUCCESS))
            return [(request.job_name, request.partition_key) for request in requests if job_id in request.job_name]

        def export(edition, at):
            instance.report_runless_asset_event(dagster.AssetMaterialization(
                asset_key=edition_lane.exports_key(job_id), partition=edition, metadata={"handoffs": ["k"]},
                tags={edition_lane.CODE_VERSION_TAG: at}))

        # Every edition was exported once, by the code before; the approved listing owes the newest alone.
        instance.add_dynamic_partitions(f"{job_id}_editions", ["20990101", "20990201"])
        for edition in ("20990101", "20990201"):
            export(edition, "the code before")
        self.assertEqual(tick(), [(f"{job_id}_editions", None)])
        instance.report_runless_asset_event(dagster.AssetMaterialization(
            asset_key=edition_lane.editions_key(job_id), metadata={"editions": ["20990201"]}))
        self.assertEqual(tick(), [(f"{job_id}_exports", "20990201")])
        export("20990201", exports_at)
        self.assertEqual(tick(), [(f"{job_id}_job", None)])

    def test_the_edition_is_switched_by_a_run_after_every_part_of_it_is_built(self):
        # The parcel lane's own run ends before the last part is built, and only this sensor starts runs meanwhile.
        module, collect_lane = collectors.load()
        real = collect_lane.contract
        switches, part, other = real()["collect"]["serving_edition_lane"], "by_pnu_court_auction_bake", "industrial_land_sale_notice_silver"
        parts = module.approved_rebuilds.edition_lanes(real())
        self.assertLessEqual({switches, part, "search_name_index_sync", "deals_sync", "factory_points_sync", "parcel_tile_bake"}, parts)
        self.assertFalse({other, "zoning_tile_bake"} & parts)
        graph = module.defs.get_repository_def().asset_graph
        assets = {switches: module.asset_key(switches), part: module.asset_key(part),
                  other: dagster.AssetKey(["iceberg", "silver", "industrial_land_sale_notice_attachment"])}
        versions = {lane: graph.get(key).code_version for lane, key in assets.items()}

        def approving():
            platform = real()
            platform["checks"]["code_changed"]["approved"] = {
                lane: {"version": version, "approved": "owner 2099-01", "max_cost_usd": 0.1} for lane, version in versions.items()}
            return platform

        module, _ = collectors.load(contract=approving)
        ask, tag = module.defs.get_sensor_def(module.approved_rebuilds.SENSOR), module.approved_rebuilds.PLAN_TAG
        instance = dagster.DagsterInstance.ephemeral()

        def tick(*ended):
            for request in ended:
                instance.add_run(dagster.DagsterRun(job_name=request.job_name, tags={tag: request.tags[tag]},
                                                    status=dagster.DagsterRunStatus.SUCCESS))
            found = ask.evaluate_tick(dagster.build_sensor_context(instance=instance, definitions=module.defs)).run_requests
            return {request.run_key.split("@")[0]: request for request in found}

        # What builds no part of it, never ended here, is not waited for.
        first = tick()
        self.assertEqual(set(first), {switches, part, other})
        self.assertEqual(set(tick(first[switches])), {part, other}, "a part is not built yet")
        last = tick(first[part])
        self.assertEqual(set(last), {module.approved_rebuilds.SWITCH, other})
        self.assertEqual(last[module.approved_rebuilds.SWITCH].job_name, module.lane_job_name(switches))
        self.assertEqual(set(tick(last[module.approved_rebuilds.SWITCH])), {other}, "asked for once")

    def test_the_unit_prices_are_baked_after_the_buildings_their_documents_follow(self):
        # Asked for beside it, the unit prices' bake waits for the buildings' documents and bakes nothing.
        module, collect_lane = collectors.load()
        real, graph = collect_lane.contract, module.defs.get_repository_def().asset_graph
        bakes = [lane for lane, each in real()["collect"]["lanes"].items() if each["command"] == collect_lane.BAKE_COMMAND]
        followed = {lane: module.approved_rebuilds.followed(real(), lane) for lane in bakes}
        buildings, prices = "by_pnu_building_bake", "by_pnu_unit_price_bake"
        self.assertEqual({lane: others for lane, others in followed.items() if others}, {prices: {buildings}})

        def approving():
            platform = real()
            platform["checks"]["code_changed"]["approved"] = {
                lane: {"version": graph.get(module.asset_key(lane)).code_version, "approved": "owner 2099-01", "max_cost_usd": 0.1}
                for lane in (buildings, prices)}
            return platform

        module, _ = collectors.load(contract=approving)
        ask, tag = module.defs.get_sensor_def(module.approved_rebuilds.SENSOR), module.approved_rebuilds.PLAN_TAG
        instance, ran = dagster.DagsterInstance.ephemeral(), []

        def tick(request=None, status=None):
            if request:
                ran.append(instance.add_run(dagster.DagsterRun(
                    job_name=request.job_name, tags={tag: request.tags[tag]}, status=status,
                    **({"parent_run_id": ran[0].run_id, "root_run_id": ran[0].run_id} if ran else {}))))
            found = ask.evaluate_tick(dagster.build_sensor_context(instance=instance, definitions=module.defs)).run_requests
            return {request.run_key.split("@")[0]: request for request in found}

        first = tick()
        self.assertEqual(set(first), {buildings})
        # A lane that failed holds what waits for it until its run is run again, which keeps the plan's tag.
        self.assertEqual(set(tick(first[buildings], dagster.DagsterRunStatus.FAILURE)), {buildings})
        self.assertEqual(set(tick(first[buildings], dagster.DagsterRunStatus.SUCCESS)), {prices})

    def test_the_plan_starts_every_step_a_lane_computes_in(self):
        # A lane's own job may hold its last step alone (2026-12-27: thirteen lanes by edition were asked to commit what
        # no approved run had exported). A step is an asset the lane's last ones stand on that no other lane makes; it
        # must be in a job the plan asks for, whatever new kind of step a lane gains.
        module, collect_lane = collectors.load()
        steps = lane_steps(module, collect_lane)
        self.assertGreater(len(steps), 50)
        self.assertEqual({lane: sorted(computed - asked) for lane, (asked, computed) in steps.items() if computed - asked}, {})
        by_steps = {lane for lane, (asked, computed) in steps.items() if len({key.split("/")[-1] for key in computed}
                                                                            & {"exports", "partitions"})}
        platform = collect_lane.contract()["collect"]["lanes"]
        self.assertEqual(by_steps, {lane for lane, each in platform.items() if each.get("editions") or "tiles" in each})


def lane_steps(module, collect_lane):
    """{load: (the assets the approved plan's jobs of it make, the assets its rows are computed in)}, of the code
    location's own graph."""
    seen = {}

    def capture(loads, assets, platform, job_list, declaration, steps, parted):
        seen.update(loads=loads, steps=steps)
        return []

    with mock.patch.object(module.approved_rebuilds, "sensors", capture):
        repository = module.definitions().get_repository_def()
    graph = repository.asset_graph

    def made(job_name):
        return set(repository.get_job(job_name).asset_layer.executable_asset_keys)

    asked = {lane: [job.name] for lane, job in seen["loads"].items()}
    asked |= {lane: [job.name for job in jobs] for lane, jobs in seen["steps"].items()}
    owner = {}
    for job in repository.get_all_jobs():
        lane = job.run_tags.get(collect_lane.LANE_TAG)
        for key in made(job.name) if lane else ():
            owner.setdefault(key, set()).add(lane)
    found = {}
    for lane, jobs in asked.items():
        computed, todo = set(), [key for key in made(jobs[-1])]
        while todo:
            key = todo.pop()
            node, makers = graph.get(key), owner.get(key, set())
            # Another lane's table (or one every tile lane writes), or a source Dagster only looks at, is an input.
            if key in computed or makers - {lane} or not (node.is_materializable or node.is_observable and makers):
                continue
            computed.add(key)
            todo.extend(graph.get(key).parent_keys)
        found[lane] = (set().union(*map(lambda name: {key.to_user_string() for key in made(name)}, jobs)),
                       {key.to_user_string() for key in computed})
    return found


if __name__ == "__main__":
    unittest.main()

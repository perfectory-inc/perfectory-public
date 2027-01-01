"""Every run task, and every task a run starts, runs on the contract's run capacity (aws-platform.contract.json
ecs.run_capacity_provider_strategy; W128, owner 2026-12-04: Fargate Spot), and each always-on service on the provider
its contract entry names (W136, owner 2026-12-11: the staff-only webserver and code server on Spot).

The class this closes: a task placed on on-demand Fargate by a launch type no one chose. dagster-aws 0.29.27's
get_task_kwargs_from_current_task copies the launch type of the task it runs in (ecs/tasks.py), so the run launcher
puts every run on the daemon's FARGATE unless its run_task_kwargs name a strategy, and a run's own tasks
(task_lane.py, maintenance.py) on the run's FARGATE unless they are placed by collect_lane.child_task_kwargs. Runs
were 48.7 USD a month on demand (Cost Explorer 2026-11-29 to 12-02).

Read from the stack, the instance and the contract as their parsers read them (aws_stack.py).
"""

import json
import pathlib
import re
import unittest

import aws_stack
from aws_stack import body

AWS = pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"
from foundation_dagster import collect_lane  # noqa: E402

STRATEGY = aws_stack.contract()["ecs"]["run_capacity_provider_strategy"]
PLATFORM = pathlib.Path(__file__).resolve().parents[2]
GRAPH = PLATFORM / "docs" / "catalog" / "pipeline-graph.v1.json"
CONTRACTS = PLATFORM / "contracts" / "lakehouse"
# The kind builds of run-gold-versions, each its job (its lane's BUILD) and its partitioning.
FOLDERS = PLATFORM / "config" / "dataset-folders.v1.json"
KINDS = PLATFORM / "services/foundation-outbox-publisher/src/kind_versions_build/kinds.rs"
# One kind as rustfmt writes it: `pub(crate) const NAME: KindBuild = KindBuild { ... };`.
KIND = re.compile(r"const \w+: KindBuild = KindBuild \{(.*?)\n\};", re.S)


def silver_tables(job, graph):
    """The Silver tables a job writes: the ends of its edges that are Silver tables."""
    nodes = {node["id"]: node for node in graph["nodes"]}
    edges = {edge["id"]: edge for edge in graph["edges"]}
    return {nodes[edges[edge]["to"]]["table_name"] for edge in job["pipeline_graph_edges"]
            if edge in edges and nodes[edges[edge]["to"]]["type"] == "silver_table"}


def refresh_units():
    """What a Silver refresh commits a release by, per table, from its lane contract as the refresh reads it
    (remote_lakehouse_job/silver_refresh): a land release staged object by object into its load branch (`member_name`,
    land.rs: a stopped run resumes at the first batch it does not hold), a compare committed bucket by bucket
    (`bucket_prefix_length` above 0), a HUB family lane's own commit in the family's run, else None: the
    release in one commit."""
    units = {}
    for path in sorted([*CONTRACTS.glob("*-source-objects.json"), *(PLATFORM / "datasets").rglob("*-source-objects.json")]):
        refresh = json.loads(path.read_text(encoding="utf-8")).get("silver_refresh") or {}
        if "table" in refresh:
            units[refresh["table"]] = ("batches" if "member_name" in refresh
                                       else "buckets" if refresh.get("compare", {}).get("bucket_prefix_length") else None)
    # A dataset folder's lane compares by buckets too, and a file a region of its source is staged as a land release's is.
    for folder in json.loads(FOLDERS.read_text(encoding="utf-8"))["folders"].values():
        lane = folder.get("lane", {})
        if "export" in lane or lane.get("refreshes"):
            by_region = any("{region}" in read.get("member", "") for read in folder["definition"]["reads"].values())
            whole = folder["definition"]["run"].get("compared_by") == 0
            units[folder["table"]] = "batches" if by_region else None if whole else "buckets"
    for path in sorted(CONTRACTS.glob("hub-lane-family-*.v1.json")):
        # A family entry's table is silver.<id> unless it names one (the file's $comment, lakehouse-domain hub_lane_family). The family's
        # one run commits each lane's release alone, in name order, the next run resuming at the lane it did not finish
        # (silver_refresh.rs, the family's job description): a table compared in one piece is still its own commit.
        for lane_id, lane in json.loads(path.read_text(encoding="utf-8"))["lanes"].items():
            units[lane.get("table", f"silver.{lane_id.replace('-', '_')}")] = "buckets" if lane.get("bucket_prefix_length") else "lane"
    return units


def sido_commits():
    """Each kind build's job and whether it commits a 시도 at a time (the head records each 시도's state and the next run
    builds the rest), those of the registry and of the dataset folders; a whole-table kind is the one commit of the whole
    table."""
    return {re.search(r'\bjob: "([^"]+)"', block).group(1): "Partitioning::Sido(" in block
            for block in KIND.findall(KINDS.read_text(encoding="utf-8"))} | folder_commits()


def folder_commits():
    """Of sido_commits, those of the dataset folders, as each says it is cut."""
    return {folder["lane"]["build"]: folder["definition"]["split"] == "sido"
            for folder in json.loads(FOLDERS.read_text(encoding="utf-8"))["folders"].values() if "build" in folder.get("lane", {})}


def resumes(lane, job, graph, units, kinds):
    """What a run of load `lane` cut midway keeps, read from what its command reads; None when nothing here shows it."""
    command = lane["command"]
    if command == "run-silver-refresh":
        tables = silver_tables(job, graph)
        if tables and all(units.get(table) for table in tables):
            return ", ".join(f"{table} by {units[table]}" for table in sorted(tables))
        return None
    if command == "run-gold-versions":
        # A build no kind of the shared driver makes (its own command) is shown to resume by nothing.
        return "its 시도 commits" if kinds.get(lane["environment"].get("BUILD")) else None
    if "serving/edition.json" in lane.get("write_prefixes", []):
        # Each part it writes is named in the list of its dataset before the next is begun (the one writer,
        # foundation-serving-files), and the next run starts from the lists.
        return "the parts its lists name"
    return None


class RunCapacityTest(unittest.TestCase):
    def test_the_run_launcher_asks_for_the_contracts_strategy(self):
        launcher = aws_stack.instance()["run_launcher"]["config"]
        self.assertEqual(launcher["run_task_kwargs"]["capacityProviderStrategy"], STRATEGY)
        self.assertNotIn("launchType", launcher["run_task_kwargs"])

    def test_the_cluster_offers_on_demand_and_every_provider_of_the_strategy(self):
        providers = body("aws_ecs_cluster_capacity_providers.platform")["capacity_providers"]
        self.assertIn('"FARGATE"', providers)
        self.assertIn("local.contract.ecs.run_capacity_provider_strategy", providers)
        self.assertTrue(all(each["capacityProvider"] in ("FARGATE", "FARGATE_SPOT") for each in STRATEGY), STRATEGY)
        self.assertNotIn("default_capacity_provider_strategy", body("aws_ecs_cluster_capacity_providers.platform"))

    def test_each_always_on_service_runs_on_the_provider_its_contract_entry_names(self):
        # On demand by a launch type, or the provider its contract entry names (ecs.service_capacity_reason, W136): no
        # service takes a provider no one chose (test_aws_autoscaling.py holds the names and the wiring).
        named = {"aws_ecs_service.dagster": "each.value.capacity_provider", "aws_ecs_service.code_server": "each.value.capacity_provider",
                 "aws_ecs_service.identity": "local.identity_service.capacity_provider"}
        services = [address for address, _ in aws_stack.blocks() if address.startswith("aws_ecs_service.")]
        self.assertTrue(set(named) <= set(services))
        for address in services:
            wanted = f'${{{named[address]} == "FARGATE" ? "FARGATE" : null}}' if address in named else "FARGATE"
            self.assertEqual(body(address).get("launch_type"), wanted, address)

    def test_a_task_a_run_starts_takes_the_strategy_in_place_of_the_copied_launch_type(self):
        copied = {"cluster": "c", "launchType": "FARGATE",
                  "networkConfiguration": {"awsvpcConfiguration": {"subnets": ["s"], "assignPublicIp": "DISABLED"}}}
        placed = collect_lane.on_run_capacity(aws_stack.contract(), copied)
        self.assertNotIn("launchType", placed)
        self.assertEqual(placed["capacityProviderStrategy"], STRATEGY)
        self.assertEqual(placed["cluster"], "c")
        self.assertEqual(placed["networkConfiguration"], copied["networkConfiguration"])

    def test_a_task_a_run_starts_follows_its_run_s_capacity_provider(self):
        copied = {"cluster": "c", "launchType": "FARGATE"}
        self.assertEqual(collect_lane.on_run_capacity(aws_stack.contract(), copied, "FARGATE")["capacityProviderStrategy"],
                         [{"capacityProvider": "FARGATE", "weight": 1}])
        self.assertEqual(collect_lane.on_run_capacity(aws_stack.contract(), copied, None)["capacityProviderStrategy"], STRATEGY)
        source = (AWS / "collect_lane.py").read_text(encoding="utf-8")
        self.assertIn('task.get("capacityProviderName"))', source)

    def test_loads_that_commit_at_the_end_and_the_file_runs_of_a_task_lane_run_on_demand_the_rest_on_spot(self):
        # W128b with W123o (2026-12-04): the backfill spgrlvvq lost 13 files to two Spot reclaims of one file run.
        # W121g (2026-12-04): two land loads were cut about 50 minutes in. W136 (2026-12-11): 309.5 vCPU-hours of runs a
        # day on demand against 1.1 on Spot, every load on demand; one that commits as it goes now runs on Spot.
        # collect_lane.contract(): a lane's started_by is its job's (SSOT item 5), not written in the contract.
        contract = collect_lane.contract()
        long = contract["ecs"]["long_run_capacity_provider_strategy"]
        self.assertEqual(long, [{"capacityProvider": "FARGATE", "weight": 1}])
        providers = body("aws_ecs_cluster_capacity_providers.platform")["capacity_providers"]
        self.assertIn("FARGATE", providers)
        lanes = contract["collect"]["lanes"]
        tasked = [lane_id for lane_id, lane in lanes.items() if (lane.get("files") or {}).get("task")]
        self.assertTrue(tasked)
        loads = [lane_id for lane_id, lane in lanes.items() if collect_lane.started_by_inputs(lane)]
        at_end = [lane_id for lane_id in loads if collect_lane.job(lane_id).get("commits") != collect_lane.AS_IT_GOES]
        self.assertTrue(at_end)
        self.assertTrue(set(loads) - set(at_end))
        for lane_id, lane in lanes.items():
            plain = collect_lane.run_tags(contract, lane_id, lane)
            if lane_id in at_end:
                self.assertEqual(json.loads(plain[collect_lane.RUN_TASK_KWARGS_TAG]), {"capacityProviderStrategy": long}, lane_id)
                continue
            self.assertNotIn(collect_lane.RUN_TASK_KWARGS_TAG, plain, lane_id)
            if not lane.get("files"):
                continue
            files = collect_lane.files_run_tags(contract, lane_id, lane)
            if lane_id in tasked:
                self.assertEqual(json.loads(files[collect_lane.RUN_TASK_KWARGS_TAG]), {"capacityProviderStrategy": long}, lane_id)
            else:
                self.assertNotIn(collect_lane.RUN_TASK_KWARGS_TAG, files, lane_id)

    def test_a_load_on_spot_loses_at_most_the_unit_in_progress(self):
        # W136 with the coordinator (2026-12-11): a load is on Spot because its job says it commits as it goes, so the
        # saying is checked against what the command reads: a job that says so falsely cannot put its load on Spot,
        # where a reclaim would repeat it whole and spend its run's one retry.
        contract, graph, units = collect_lane.contract(), json.loads(GRAPH.read_text(encoding="utf-8")), refresh_units()
        kinds = sido_commits()
        on_spot = 0
        for lane_id, lane in contract["collect"]["lanes"].items():
            if not collect_lane.started_by_inputs(lane) or collect_lane.RUN_TASK_KWARGS_TAG in collect_lane.run_tags(
                    contract, lane_id, lane):
                continue
            on_spot += 1
            with self.subTest(lane_id):
                self.assertIsNotNone(resumes(lane, collect_lane.job(lane_id), graph, units, kinds),
                                     f"{lane_id} ({lane['command']}) says it commits as it goes and nothing here shows "
                                     "what a cut run keeps: declare commits at_end, or show it in resumes()")
        self.assertTrue(on_spot)

    def test_a_load_that_resumes_states_how_it_commits(self):
        # 2026-12-19: the host job list's commits went with it (SSOT 19, 2026-12-16) and 36 loads that resume fell to on
        # demand unsaid; a load this file shows to resume states as_it_goes (Spot) or at_end, never nothing.
        contract, graph, units = collect_lane.contract(), json.loads(GRAPH.read_text(encoding="utf-8")), refresh_units()
        kinds = sido_commits()
        for lane_id, lane in contract["collect"]["lanes"].items():
            job = collect_lane.job(lane_id)
            if collect_lane.started_by_inputs(lane) and resumes(lane, job, graph, units, kinds):
                with self.subTest(lane_id):
                    self.assertIn(job.get("commits"), (collect_lane.AS_IT_GOES, "at_end"), lane_id)

    def test_every_kind_build_is_read_with_its_commits(self):
        kinds = sido_commits()
        self.assertEqual(len(kinds) - len(folder_commits()),
                         KINDS.read_text(encoding="utf-8").count("KindBuild = KindBuild {"), kinds)
        self.assertTrue(any(kinds.values()), "a kind commits a 시도 at a time")
        self.assertFalse(all(kinds.values()), "a kind commits the whole table once")
        builds = {lane.get("environment", {}).get("BUILD") for lane in aws_stack.contract()["collect"]["lanes"].values()
                  if lane["command"] == "run-gold-versions"}
        self.assertLessEqual(set(kinds), builds, "each kind has its lane")

    def test_a_gold_build_says_it_commits_as_it_goes_exactly_when_it_commits_a_sido_at_a_time(self):
        # Dagster cuts into 시도 partitions the builds whose job commits as it goes
        # (collect_lane.cut_into_sido), and a build that commits a 시도 at a time refuses a run that names no partition
        # (kind_versions_build PARTITIONS_ENV): seven land builds that committed by 시도 unsaid would have run no more.
        kinds = sido_commits()
        for lane_id, lane in collect_lane.contract()["collect"]["lanes"].items():
            if lane["command"] == "run-gold-versions":
                with self.subTest(lane_id):
                    # A build outside the kind registry (the place link, the place id) commits its table whole.
                    self.assertEqual(collect_lane.job(lane_id).get("commits") == collect_lane.AS_IT_GOES,
                                     kinds.get(lane["environment"]["BUILD"], False))

    def test_a_silver_refresh_in_one_commit_is_not_shown_to_resume(self):
        graph = {"nodes": [{"id": "t", "type": "silver_table", "table_name": "silver.t"}],
                 "edges": [{"id": "e", "to": "t"}]}
        lane, job = {"command": "run-silver-refresh"}, {"pipeline_graph_edges": ["e"]}
        self.assertIsNone(resumes(lane, job, graph, {"silver.t": None}, {}))
        self.assertIsNotNone(resumes(lane, job, graph, {"silver.t": "buckets"}, {}))
        self.assertIsNone(resumes({"command": "run-court-auction-silver"}, job, graph, {}, {}))
        built = {"command": "run-gold-versions", "environment": {"BUILD": "build-x"}}
        self.assertIsNone(resumes(built, job, graph, {}, {"build-x": False}))
        self.assertIsNone(resumes(built, job, graph, {}, {}))
        self.assertIsNotNone(resumes(built, job, graph, {}, {"build-x": True}))

    def test_only_child_task_kwargs_copies_the_run_task(self):
        callers = sorted(path.name for path in AWS.glob("*.py")
                         if re.search(r"get_task_kwargs_from_current_task\(", path.read_text(encoding="utf-8")))
        self.assertEqual(callers, ["collect_lane.py"])


if __name__ == "__main__":
    unittest.main()

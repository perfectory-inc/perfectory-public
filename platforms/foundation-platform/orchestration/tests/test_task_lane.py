"""The files of a lane that run in an ECS task of their own (orchestration/foundation_dagster/task_lane.py), and the one architecture exception they carry.

Every AWS task and run is Graviton: the release builds the AWS images for linux/arm64 only,
so a task definition on another architecture runs an image built for it or fails at its first start with
"exec format error". The V-World sweep's RAON archives' task is the one exception (the vendor's agent is amd64 only), a
step of that lane and not a lane (coordinator 2026-12-03 option B), named in the contract with its reason; a second one
needs its own entry and its own image, and this test refuses it until then. A lane's whole run goes to a task of its
own (`task`) only on the tiles image (W135, coordinator 2026-12-09: the map tile bakes' GDAL and tippecanoe).
"""
from __future__ import annotations

import base64
import json
import os
import pathlib
import re
import sys
import unittest
from unittest import mock
import zlib

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]

from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import run_sizes  # noqa: E402
from foundation_dagster import task_lane  # noqa: E402
import aws_stack  # noqa: E402

CONTRACT = collect_lane.contract()
# The one step off Graviton (coordinator 2026-12-03): the RAON K agent ships for amd64 alone.
EXCEPTIONS = {"vworld_dataset_sweep": "X86_64"}
SWEEP = CONTRACT["collect"]["lanes"]["vworld_dataset_sweep"]
DAGSTER = PLATFORM / "orchestration" / "deploy"


def pins(path):
    return dict(re.findall(r"^([a-z0-9_.-]+)==(\S+)", path.read_text(encoding="utf-8"), re.MULTILINE))


class OnlyTheNamedLaneLeavesGraviton(unittest.TestCase):
    def test_every_task_definition_of_the_aws_stacks_is_arm64_or_the_contract_s(self):
        found = []
        for stack in ("aws", "aws-lakekeeper"):
            for tf in sorted((PLATFORM / "infra" / stack).glob("*.tf")):
                for value in re.findall(r"cpu_architecture\s*=\s*(\S+)", tf.read_text(encoding="utf-8")):
                    found.append((tf.name, value))
        self.assertTrue(found)
        for name, value in found:
            with self.subTest(file=name):
                if value in ("each.value.cpu_architecture", "task.cpu_architecture"):
                    self.assertEqual(name, "task-lanes.tf", "only the task lanes read their architecture")
                else:
                    self.assertEqual(value, '"ARM64"')

    def test_the_runs_and_the_vendor_function_are_arm64(self):
        launcher = (DAGSTER / "dagster.yaml").read_text(encoding="utf-8")
        self.assertRegex(launcher, r"cpuArchitecture: ARM64")
        self.assertIn('architectures    = ["arm64"]', (PLATFORM / "infra" / "aws" / "collect.tf").read_text(encoding="utf-8"))

    def test_the_contract_names_each_exception_with_its_reason(self):
        lanes = task_lane.task_lanes(CONTRACT)
        off = {job_id: collect_lane.task_of(lane)["cpu_architecture"] for job_id, lane in lanes.items()
               if collect_lane.task_of(lane)["cpu_architecture"] != "ARM64"}
        self.assertEqual(off, EXCEPTIONS)
        for job_id, lane in lanes.items():
            with self.subTest(lane=job_id):
                self.assertIn(collect_lane.task_of(lane)["cpu_architecture"], ("ARM64", "X86_64"))
                self.assertGreater(len(collect_lane.task_of(lane)["architecture_reason"]), 80)

    def test_a_lane_s_own_task_is_a_tool_image_s_on_graviton(self):
        # W135 (coordinator 2026-12-09): a lane's whole run goes to a task of its own only for tools no lane image may
        # carry, the map tile bakes' GDAL and tippecanoe and the notices' PDF and HWP readers; its files' task stays the one step off Graviton.
        for job_id, lane in CONTRACT["collect"]["lanes"].items():
            if "task" in lane:
                with self.subTest(lane=job_id):
                    self.assertIn(lane["task"]["image"], ("tiles", "documents"))
                    self.assertEqual(lane["task"]["cpu_architecture"], "ARM64")
                    self.assertNotIn("task", lane.get("files", {}), "one task a lane")

    def test_each_task_lane_s_image_is_a_release_variable_of_the_stack(self):
        stack = (PLATFORM / "infra" / "aws" / "task-lanes.tf").read_text(encoding="utf-8")
        variables = CONTRACT["ci"]["stacks"]["platform"]["variables"]
        for job_id, lane in task_lane.task_lanes(CONTRACT).items():
            image = collect_lane.task_of(lane)["image"]
            with self.subTest(lane=job_id):
                self.assertIn(image, CONTRACT["ci"]["images"]["repositories"])
                self.assertIn(f"{image} = var.{image}_image", stack)
                self.assertIn(f"{image}_image", variables)


class TheTaskRunsAsItsOwnLeastRole(unittest.TestCase):
    """W123m (a security review of #1935/#1950): the RAON task ran as the lane's role, which its files step also holds
    to start tasks and pass roles, so the vendor's agent in that task could have done both. The task's own role
    asks only its lane's vend alias (the lane's R2 prefixes, never another's) and reads only the database role and its
    lane's source keys."""

    POLICY = "data.aws_iam_policy_document.task_lane"

    def statements(self):
        policy = aws_stack.body(self.POLICY)
        dynamic = [content for block in policy.get("dynamic", {}).get("statement", []) for content in block["content"]]
        return [*policy["statement"], *dynamic]

    def test_the_task_definition_names_the_task_role(self) -> None:
        task = aws_stack.body("aws_ecs_task_definition.task_lane")
        self.assertEqual(task["task_role_arn"], "${aws_iam_role.task_lane[each.key].arn}")
        passes = aws_stack.statements("data.aws_iam_policy_document.task_lane_run")["PassTheTaskItsRoles"]
        self.assertEqual(passes["resources"], ["${aws_iam_role.task_lane_execution[each.key].arn}",
                                               "${aws_iam_role.task_lane[each.key].arn}"])

    def test_the_task_role_neither_starts_tasks_nor_passes_roles(self) -> None:
        actions = [action for statement in self.statements() for action in statement["actions"]]
        # The catalog client's two (W135: the tile steps read the served table in the task), only for a lane the
        # Lakekeeper declaration grants and only its own parameters (test_its_keys_are_its_lanes_alone).
        self.assertEqual(sorted(set(actions)), ["kms:Decrypt", "lambda:InvokeFunction", "secretsmanager:GetSecretValue",
                                                "ssm:GetParameters"])
        self.assertFalse([action for action in actions if action.split(":")[0] in {"ecs", "iam", "s3", "sts"}])
        # What it reaches of S3 is its lane's places in the work store, and its tables once they are at AWS Glue's catalog,
        # as its run does.
        self.assertEqual(aws_stack.body(self.POLICY)["source_policy_documents"],
                         aws_stack.body("data.aws_iam_policy_document.lane")["source_policy_documents"])
        self.assertFalse([statement for statement in self.statements() if statement.get("effect") == "Deny"
                          or "not_actions" in statement or "not_resources" in statement])

    def test_its_keys_are_its_lanes_alone(self) -> None:
        resources = {statement["sid"]: statement["resources"] for statement in self.statements()}
        self.assertEqual(resources["AskTheVendorForThisLane"], ["${aws_lambda_alias.lane[each.key].arn}"])
        self.assertEqual(resources["ReadTheDatabaseRole"], ["${local.lane_database_secret[each.key]}"])
        self.assertEqual(resources["ReadItsSourceKeys"],
                         "${[for name in statement.value : aws_secretsmanager_secret.source[name].arn]}")
        dynamic = aws_stack.body(self.POLICY)["dynamic"]["statement"]
        self.assertEqual([block["for_each"] for block in dynamic],
                         ["${length(local.collect.lanes[each.key].secrets) > 0 ? "
                          "[local.collect.lanes[each.key].secrets] : []}",
                          "${contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []}",
                          "${contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []}"])
        # Its catalog client is the lane's own (the run role's statements, collect.tf): its client's parameters and the
        # decryption of its own client secret alone.
        lane = {block["content"][0]["sid"]: block["content"][0] for block in aws_stack.body("data.aws_iam_policy_document.lane")["dynamic"]["statement"]}
        for sid in ("ReadItsCatalogClient", "DecryptItsClientSecret"):
            self.assertEqual(resources[sid], lane[sid]["resources"], sid)
        self.assertEqual(resources["ReadItsCatalogClient"],
                         "${concat([for field in [\"client_id\", \"client_secret\"] : "
                         "\"${local.lakekeeper_parameters}/principal/${statement.value}/${field}\"], local.lakekeeper_catalog)}")
        # The source slots admit the task's role, or its command could not read its keys.
        deny = aws_stack.statements("data.aws_iam_policy_document.source_secret")["OnlyItsLanesRead"]
        self.assertIn("aws_iam_role.task_lane", aws_stack.references(deny["condition"]))


class PipesFindsItsTasksLog(unittest.TestCase):
    """W123m: a role that reads its ECS task's messages through Pipes (dagster_aws.pipes.PipesECSClient's CloudWatch
    reader: the task lanes, task_lane.py, and the maintenance Spark task, maintenance.py) first asks whether the
    task's stream exists, DescribeLogStreams on the log group (dagster-aws 0.29.27 pipes/message_readers.py
    PipesCloudWatchLogReader.target_is_readable). The RAON files run e4063e28 (2026-12-03) had only GetLogEvents on
    its stream, lost every message to AccessDeniedException and could not report its task."""

    @staticmethod
    def reading(statement):
        resources = statement.get("resources", [])
        resources = resources if isinstance(resources, list) else [resources]
        return "logs:GetLogEvents" in statement.get("actions", []) and any(resource.endswith("/*}") or resource.endswith("/*")
                                                                     for resource in resources)

    def test_every_pipes_log_reader_can_find_its_stream(self) -> None:
        documents = aws_stack.stack()["data"]["aws_iam_policy_document"]
        readers = {name for name, body in documents.items()
                   if any(self.reading(statement) for statement in body.get("statement", []))}
        self.assertEqual(readers, {"task_lane_run", "maintenance"})
        for name in readers:
            finds = [statement for statement in documents[name]["statement"]
                     if statement.get("actions") == ["logs:DescribeLogStreams"]]
            self.assertEqual([statement["resources"] for statement in finds],
                             [["${aws_cloudwatch_log_group.dagster.arn}"]], name)


class TheTaskRunnersPythonIsTheLocations(unittest.TestCase):
    def test_every_shared_pin_is_the_aws_lock_s(self):
        lane = pins(DAGSTER / "requirements-task-lane.txt")
        aws = pins(DAGSTER / "requirements-aws.txt")
        self.assertIn("boto3", lane)
        self.assertIn("dagster-pipes", lane)
        self.assertEqual({name: version for name, version in lane.items() if aws.get(name) != version}, {})


def message(method, **params):
    return {"__dagster_pipes_version": "0.1", "method": method, "params": params}


def a_run(run_id="run-1", **tags):
    """A run as the queue let it in, with `tags`."""
    return mock.Mock(run_id=run_id, tags=tags)


class OneLaneOnePlanItsTaskTakesTheRest(unittest.TestCase):
    """Coordinator 2026-12-03 option B: one writer per source, so the plan adds the task's files as the lane's own
    partitions and only their step runs elsewhere."""

    def test_the_plan_s_task_files_are_partitions_with_the_task_s_prefix_and_split_back(self):
        prefix = SWEEP["files"]["task"]["key_prefix"]
        keys = ["20991231DS99999-1-20261101", *task_lane.task_keys(SWEEP, ["20991231DS99999-9-20261101"])]
        self.assertEqual(keys[1], prefix + "20991231DS99999-9-20261101")
        self.assertEqual(task_lane.split(SWEEP, keys), (["20991231DS99999-1-20261101"], ["20991231DS99999-9-20261101"]))
        hub = CONTRACT["collect"]["lanes"]["building_register_titles_collect"]
        self.assertEqual(task_lane.split(hub, ["a", prefix + "b"]), (["a", prefix + "b"], []))

    def test_a_daily_plan_gives_its_task_the_contract_s_count_and_an_attended_run_its_own(self):
        # W123o: the backlog is running, so the daily plans take the new RAON files (the contract keeps no
        # attended_only; a daily plan that set `{env_prefix}_MAX_TASK_FILES` to 0 would hold the task back again).
        env = SWEEP["env_prefix"] + "_MAX_TASK_FILES"
        self.assertNotIn("attended_only", SWEEP["files"]["task"])
        self.assertEqual(task_lane.plan_environment(SWEEP, {}), {env: str(SWEEP["files"]["task"]["files_per_run"])})
        self.assertEqual(task_lane.plan_environment(SWEEP, {task_lane.MAX_TASK_FILES_TAG: "600"}), {env: "600"})
        with self.assertRaises(collect_lane.RunFailed):
            task_lane.plan_environment(SWEEP, {task_lane.MAX_TASK_FILES_TAG: "one"})
        hub = CONTRACT["collect"]["lanes"]["building_register_titles_collect"]
        self.assertEqual(task_lane.plan_environment(hub, {task_lane.MAX_TASK_FILES_TAG: "1"}), {})

    def test_the_task_s_command_and_environment_are_its_own(self):
        task = SWEEP["files"]["task"]
        self.assertEqual(collect_lane.command(SWEEP, "publisher", ["r"], task=True), ["publisher", task["command"]])
        self.assertEqual(collect_lane.command(SWEEP, "publisher", ["r"]), ["publisher", SWEEP["files"]["command"]])


class TheTaskReportsAsTheLaneRunner(unittest.TestCase):
    def test_the_task_starts_the_lane_s_family_with_the_runner_and_its_releases(self):
        task = SWEEP["files"]["task"]
        params = task_lane.task_params(CONTRACT, SWEEP, "vworld_dataset_sweep", a_run(), {"cluster": "c"},
                                       ["20991231DS99999-9-20261101", "20991231DS99999-8-20261101"])
        self.assertEqual(params["cluster"], "c")
        self.assertEqual(params["taskDefinition"], task["family"])
        [override] = params["overrides"]["containerOverrides"]
        self.assertEqual(override["name"], task["container"])
        self.assertEqual(override["command"][0], task["python"])
        self.assertEqual(override["command"][2:],
                         ["vworld_dataset_sweep", "run-1", "20991231DS99999-9-20261101,20991231DS99999-8-20261101"])
        self.assertTrue(override["command"][1].endswith("task_lane.py"))
        # Its image holds no baked versions: the run gives it the lane's.
        self.assertEqual(override["environment"], task_lane.version_environment(SWEEP))
        self.assertEqual(override["environment"],
                         [{"name": collect_lane.CODE_VERSION_ENV, "value": collect_lane.code_version(SWEEP)}])

    def test_the_task_lists_only_the_endpoints_its_plan_named(self):
        # W123n: every RAON file's run listed every V-World endpoint (108 s of its 270 s, 2026-12-03).
        params = task_lane.task_params(CONTRACT, SWEEP, "vworld_dataset_sweep", a_run(), {},
                                       ["20991231DS99999-9-20261101"], ["vworld-dataset-synthetic"])
        [override] = params["overrides"]["containerOverrides"]
        self.assertEqual(override["command"][-1], "vworld-dataset-synthetic")
        self.assertEqual(task_lane.listing_environment(SWEEP, ["a", "b"]),
                         {f"{SWEEP['env_prefix']}_FILE_ENDPOINTS": "a,b"})
        self.assertEqual(task_lane.listing_environment(SWEEP, None), {}, "a plan that named none: every endpoint")

    def test_a_task_s_overrides_stay_inside_run_task_s_limit(self):
        releases = [f"20991231DS99999-{number}-20261101" for number in range(10000, 10000 + task_lane.TASK_RELEASES)]
        params = task_lane.task_params(CONTRACT, SWEEP, "vworld_dataset_sweep", a_run("0" * 36), {}, releases)
        # RunTask's overrides are at most 8,192 characters; the Pipes bootstrap variables take the rest, once in each of
        # the task's two containers (files.task.agent; measured 2026-12-04: 492 characters a container).
        self.assertLess(len(json.dumps(params["overrides"])), 4096)

    def test_the_tasks_answers_merge_under_their_partition_keys(self):
        def done(word, files, seconds):
            return {"outcome": word, "seconds": seconds,
                    "report": collect_lane.Report(outcome=word, summary={"files": files, "measured": {"zip": 1}})}
        merged = task_lane.merged([done("unchanged", {"a": {"status": "skipped_existing"}}, 1.0),
                                   done("changed", {"b": {"status": "succeeded"}}, 2.0)], "raon-")
        self.assertEqual(merged["outcome"], "changed")
        self.assertEqual(merged["seconds"], 3.0)
        self.assertEqual(set(merged["report"].summary["files"]), {"raon-a", "raon-b"})
        self.assertEqual(merged["report"].summary["measured"], {"zip": 2})

    def test_the_command_s_materialization_makes_its_report(self):
        ran = [message("opened", extras={}),
               message("report_asset_materialization", asset_key="collect/x", data_version=None,
                       metadata={"outcome": {"raw_value": "changed", "type": "__infer__"},
                                 "summary": {"raw_value": {"files": {}}, "type": "__infer__"}}),
               message("closed", exception=None)]
        self.assertEqual(task_lane.report_of(ran, 0, {}), collect_lane.Report(outcome="changed", summary={"files": {}}))
        self.assertEqual(task_lane.report_of([], 1, {}).failed, "the command exited 1")
        # How it exited goes back to the run, which decides from it whether the step runs again (retried_in_run).
        self.assertEqual(task_lane.report_of([], 65, {}).code, 65)
        self.assertIsNone(task_lane.report_of(ran, 0, {}).code)

    def test_a_gate_that_only_shows_is_no_input_the_command_waits_for(self):
        ran = [message("report_asset_check", asset_key="iceberg/gold/x", check_name="a_gate", passed=False, severity="WARN",
                       metadata={})]
        self.assertIsNone(task_lane.report_of(ran, 0, {"ready_check": "ready", "done_check": "loaded"}).waiting)

    def test_the_command_runs_under_a_session_of_its_own(self):
        seen = {}

        def run(argv, env, check):
            def decoded(name):
                return json.loads(zlib.decompress(base64.b64decode(env[name])))
            seen["context"] = decoded(task_lane.CONTEXT_ENV)["data"]
            path = pathlib.Path(decoded(task_lane.MESSAGES_ENV)["path"])
            path.write_text(json.dumps(check_message) + "\n", encoding="utf-8")
            seen["argv"] = argv
            return type("Completed", (), {"returncode": 0})()

        check_message = message("report_asset_materialization", asset_key="collect/x", data_version=None,
                                metadata={"outcome": {"raw_value": "unchanged", "type": "__infer__"}})
        pipes = mock.Mock(asset_keys=["collect/x"], extras={"ready_check": "ready"})
        report = task_lane.session_launch(["publisher", "collect"], {"A": "1", task_lane.MESSAGES_ENV: "outer"},
                                          pipes, run=run)
        self.assertEqual(report.outcome, "unchanged")
        self.assertEqual(seen["context"], {"asset_keys": ["collect/x"], "extras": {"ready_check": "ready"}})
        pipes.report_asset_materialization.assert_called_once_with(
            asset_key="collect/x", metadata=check_message["params"]["metadata"], data_version=None)
        self.assertEqual(seen["argv"], ["publisher", "collect"])

    def test_the_command_gets_the_task_s_own_environment_under_the_lane_s(self):
        # 2026-12-03 13:28Z, run 0c63ab96: the first RAON task's command ran with only the lane's variables, no PATH,
        # and Python found no foundation-outbox-publisher (in /usr/local/bin); the task definition's environment
        # (BATCH_ENTRYPOINT) never reached it either. The session is built as PipesSubprocessClient builds it.
        seen = {}

        def run(argv, env, check):
            seen.update(env)
            return type("Completed", (), {"returncode": 0})()

        with mock.patch.dict(os.environ, {"PATH": "/usr/local/bin:/usr/bin", "BATCH_ENTRYPOINT_X": "/app/batch",
                                          "A": "task"}):
            task_lane.session_launch(["foundation-outbox-publisher", "collect"],
                                     {"A": "lane", task_lane.MESSAGES_ENV: "outer"},
                                     mock.Mock(asset_keys=["collect/x"], extras={}), run=run)
        self.assertEqual(seen["PATH"], "/usr/local/bin:/usr/bin")
        self.assertEqual(seen["BATCH_ENTRYPOINT_X"], "/app/batch")
        self.assertEqual(seen["A"], "lane", "the lane's variables over the task's")
        self.assertNotEqual(seen[task_lane.MESSAGES_ENV], "outer", "the session's own messages file")

    def test_the_run_answers_from_the_task_s_last_message(self):
        done = task_lane.answer("x", [{"outcome": "changed", "seconds": 3.0, "ran": True, "summary": {"a": 1},
                                       "state_read": None, "state_written": None}])
        self.assertEqual((done["outcome"], done["seconds"], done["report"].summary), ("changed", 3.0, {"a": 1}))
        with self.assertRaises(collect_lane.NotReady) as waiting:
            task_lane.answer("x", [{"waiting": "the import", "ran": True, "summary": None}])
        self.assertTrue(waiting.exception.ran)
        with self.assertRaises(collect_lane.RunFailed) as failed:
            task_lane.answer("x", [{"failed": "the vendor refused", "ran": False, "summary": None}])
        self.assertIsNone(failed.exception.report)
        with self.assertRaises(collect_lane.RunFailed):
            task_lane.answer("x", [])



class TheAgentRunsApart(unittest.TestCase):
    """W123o (coordinator 2026-12-04, the W123n proposal): the vendor's closed agent ran as the batch's user beside the
    lane runner, the batch and the publisher, so it could read /proc/<pid>/environ of each (the database URL, the lane's
    writer pair, the task role's credential URI). It runs in a container of its own now."""

    AGENT = SWEEP["files"]["task"]["agent"]
    WORKER = PLATFORM / "services" / "foundation-provider-acquisition-worker" / "scripts"

    def test_the_agent_has_its_own_container_and_user(self):
        self.assertNotEqual(self.AGENT["container"], SWEEP["files"]["task"]["container"])
        self.assertNotIn(self.AGENT["user"], {"app", "root", "0"})

    def test_the_agent_starts_with_nothing_of_the_task_s_environment(self):
        # ECS gives every container the task role's credential URI and Pipes its session: env -i drops both at PID 1.
        entry = self.AGENT["entry_point"]
        self.assertEqual(entry[:2], ["/usr/bin/env", "-i"])
        self.assertEqual({item.split("=", 1)[0] for item in entry[2:-1]}, {"DISPLAY", "HOME", "PATH", "LANG"})
        self.assertEqual(entry[-1], "/usr/local/bin/raon-agent-entrypoint.sh")

    def test_the_task_definition_keeps_the_agent_apart(self):
        stack = (PLATFORM / "infra" / "aws" / "task-lanes.tf").read_text(encoding="utf-8")
        agent = stack[stack.index("name                   = agent.container"):]
        agent = agent[:agent.index("} if agent != null]))")]
        for line in ("essential              = false", "user                   = agent.user",
                     "entryPoint             = agent.entry_point"):
            self.assertIn(line, agent)
        # A health check runs with the container's environment, the credential URI with it, beside the agent; a shared
        # PID namespace would undo the split.
        for word in ("environment", "healthCheck", "pidMode", "secrets"):
            self.assertNotIn(word, agent)
        self.assertNotIn("pidMode", stack)
        self.assertIn('dependsOn   = [{ containerName = agent.container, condition = "START" }]', stack)

    def test_the_one_shared_directory_is_the_ready_file_s(self):
        ready = pathlib.PurePosixPath(self.AGENT["ready_file"])
        image = (DAGSTER / "Dockerfile.aws-raon").read_text(encoding="utf-8")
        self.assertIn(f'VOLUME ["{ready.parent}"]', image)
        self.assertIn(f"chown {self.AGENT['user']}:{self.AGENT['user']} {ready.parent}", image)
        self.assertIn(f"raon-agent-entrypoint.sh {self.AGENT['entry_point'][-1]}", image)
        for script in ("raon-agent-entrypoint.sh", "raon-batch-entrypoint.sh"):
            self.assertIn(f'"${{RAON_AGENT_READY_FILE:-{ready}}}"', (self.WORKER / script).read_text(encoding="utf-8"))

    def test_the_batch_no_longer_starts_the_agent_and_the_agent_ends_cleanly_on_a_stop(self):
        batch = (self.WORKER / "raon-batch-entrypoint.sh").read_text(encoding="utf-8")
        self.assertNotIn("raonk-2018 ", batch)
        self.assertNotIn("Xvfb ", batch)
        agent = (self.WORKER / "raon-agent-entrypoint.sh").read_text(encoding="utf-8")
        # Dagster Pipes fails a run whose task has any container ending with a nonzero status (dagster-aws 0.29.27).
        self.assertIn("trap stop TERM INT", agent)
        self.assertIn("  exit 0\n}", agent)

    def test_pipes_reads_the_task_s_container(self):
        ran, context = {}, mock.Mock(run=a_run("r"))

        class Client:
            def __init__(self, **_):
                pass

            def run(self, **kwargs):
                ran.update(kwargs)
                return mock.Mock(get_custom_messages=lambda: [{"outcome": "changed", "seconds": 1.0, "ran": True,
                                                              "summary": None, "state_read": None,
                                                              "state_written": None}])

        pipes = mock.Mock(PipesECSClient=Client, PipesCloudWatchMessageReader=mock.Mock())
        with mock.patch.dict(sys.modules, {"boto3": mock.Mock(), "dagster_aws.pipes": pipes}), \
                mock.patch.object(collect_lane, "child_task_kwargs", return_value={}):
            task_lane.collect(context, "vworld_dataset_sweep", SWEEP, CONTRACT, ["20991231DS99999-1-20261101"])
        self.assertEqual(ran["pipes_container_name"], SWEEP["files"]["task"]["container"])

if __name__ == "__main__":
    unittest.main()


# A tile bake lane as the contract declares one (W135): its whole run in the tiles task.
TILES_LANE = {"command": "run-synthetic-tile-bake", "env_prefix": "FOUNDATION_PLATFORM_SYNTHETIC_TILES",
              "task": {"family": "perfectory-platform-synthetic-tiles", "container": "tiles", "image": "tiles",
                       "python": "/usr/bin/python3", "cpu_architecture": "ARM64", "environment": {"UNIT": "synthetic"}}}


class ALanesWholeRunInItsTask(unittest.TestCase):
    """W135: a tile bake lane's command runs in the tiles task, started by its run through Pipes as the RAON files'
    task is; the task runs collect_lane.collect on the lane's own command with the task's environment."""

    def test_the_run_starts_the_lane_s_family_with_the_runner_and_no_releases(self):
        params = task_lane.lane_task_params(TILES_LANE, "synthetic_tile_bake", a_run(), {"cluster": "c"},
                                            {"FOUNDATION_PLATFORM_SYNTHETIC_TILES_PREFIXES": "first"})
        self.assertEqual((params["cluster"], params["taskDefinition"]), ("c", "perfectory-platform-synthetic-tiles"))
        [override] = params["overrides"]["containerOverrides"]
        self.assertEqual(override["name"], "tiles")
        self.assertEqual(override["command"][0], "/usr/bin/python3")
        self.assertTrue(override["command"][1].endswith("task_lane.py"))
        self.assertEqual(override["command"][2:], ["synthetic_tile_bake", "run-1"])
        version = task_lane.version_environment(TILES_LANE)
        self.assertEqual(override["environment"],
                         [*version, {"name": "FOUNDATION_PLATFORM_SYNTHETIC_TILES_PREFIXES", "value": "first"}])
        [plain] = task_lane.lane_task_params(TILES_LANE, "j", a_run(), {}, {})["overrides"]["containerOverrides"]
        self.assertEqual(plain["environment"], version, "the tiles image holds no baked versions: the run gives it")

    def test_the_task_is_as_large_as_the_queue_said(self):
        size = {"cpu": 2048, "memory": 8192, "ephemeral_storage_gib": 60}

        def asked(run):
            overrides = task_lane.lane_task_params(TILES_LANE, "j", run, {}, {})["overrides"]
            return {name: value for name, value in overrides.items() if name != "containerOverrides"}

        self.assertEqual(asked(a_run(**{run_sizes.TASK_SIZE_TAG: json.dumps(size)})),
                         {"cpu": "2048", "memory": "8192", "ephemeralStorage": {"sizeInGiB": 60}})
        self.assertEqual(asked(a_run())["memory"], str(run_sizes.FIRST["memory"]), "a run started past the queue")

    def test_the_task_runs_the_lane_s_own_command_with_the_task_s_environment(self):
        self.assertIs(collect_lane.task_of(TILES_LANE), TILES_LANE["task"])
        self.assertIs(collect_lane.task_of(SWEEP), SWEEP["files"]["task"])
        self.assertIsNone(collect_lane.task_of(CONTRACT["collect"]["lanes"]["building_register_titles_collect"]))
        self.assertEqual(collect_lane.command(TILES_LANE, "publisher", None, task=True),
                         ["publisher", "run-synthetic-tile-bake"])
        self.assertEqual(task_lane.task_lanes({"collect": {"lanes": {"t": TILES_LANE, "s": SWEEP, "h": {}}}}),
                         {"t": TILES_LANE, "s": SWEEP})

"""The services go back to what they ran under a release before (foundation_dagster/service_back.py, the word `back`, and
scripts/deploy/service_back.py, a runner's way to it), here against a fake ECS and a fake bucket."""

from __future__ import annotations

import datetime
import importlib.util
import io
import json
import unittest
from unittest import mock

import aws_stack
from foundation_dagster import service_back

PATH = aws_stack.ROOT / "scripts" / "deploy" / "service_back.py"
PROJECT = aws_stack.contract()["tags"]["project"]
MEMBER, STAFF, MADE = f"{PROJECT}-member-api", f"{PROJECT}-staff", f"{PROJECT}-made"
# Each service's deployments: when, and what it replaced (None: it made the service).
DEPLOYED = {
    MEMBER: [("2026-12-31T13:20:00+00:00", "member:7"), ("2026-12-31T22:05:00+09:00", "member:6"), ("2026-12-30T10:00:00+00:00", "member:5")],
    STAFF: [("2026-12-30T10:00:00+00:00", "staff:3")],
    MADE: [("2026-12-31T13:06:00+00:00", None)],
    "code-foundation-aws": [("2026-12-31T13:07:00+00:00", "code:9")],
}
RUNS = {MEMBER: "member:8", STAFF: "staff:4", MADE: "made:1", "code-foundation-aws": "code:10"}


def load():
    spec = importlib.util.spec_from_file_location("runners_service_back", PATH)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class FakeEcs:
    """The answers of the calls service_back.py makes; `keeps`: a service whose new tasks do not start, which ECS keeps.
    A service it moved stands at the second look."""

    def __init__(self, keeps: str = "") -> None:
        self.keeps, self.runs, self.moved, self.looks = keeps, dict(RUNS), {}, 0

    def __call__(self, call: str, **asked) -> dict:
        if call == "list_services":
            names = list(DEPLOYED)
            return {"serviceArns": [f"arn:service/cluster/{name}" for name in names[2:]]} if "nextToken" in asked else \
                {"serviceArns": [f"arn:service/cluster/{name}" for name in names[:2]], "nextToken": "more"}
        if call == "list_service_deployments":
            since = service_back.at(asked["createdAt"]["after"])
            return {"serviceDeployments": [{"serviceDeploymentArn": f"{asked['service']}|{replaced}", "createdAt": at}
                                           for at, replaced in DEPLOYED[asked["service"]] if service_back.at(at) > since]}
        if call == "describe_service_deployments":
            replaced = asked["serviceDeploymentArns"][0].split("|")[1]
            return {"serviceDeployments": [{"sourceServiceRevisions": [] if replaced == "None" else [{"arn": replaced}]}]}
        if call == "describe_service_revisions":
            return {"serviceRevisions": [{"taskDefinition": asked["serviceRevisionArns"][0]}]}
        if call == "update_service":
            self.moved[asked["service"]] = asked["taskDefinition"]
            if asked["service"] != self.keeps:
                self.runs[asked["service"]] = asked["taskDefinition"]
            return {}
        assert call == "describe_services", call
        self.looks += 1
        return {"services": [{"serviceName": name, "taskDefinition": self.runs[name], "deployments": [{}] * (2 if self.looks == 1 else 1),
                              "runningCount": 1, "desiredCount": 1} for name in asked["services"]]}


class TheServicesGoBack(unittest.TestCase):
    def put_back(self, names: list[str] | None, since: str, **fake) -> dict:
        ecs = FakeEcs(**fake)
        with mock.patch("builtins.print"), mock.patch.object(service_back.time, "sleep"):
            service_back.put_back(ecs, service_back.services(ecs) if names is None else names, since)
        return ecs.moved

    def test_each_goes_to_what_its_first_deployment_after_the_time_replaced(self) -> None:
        # Not what its newest replaced: that one was the newer release's own. A service not deployed since stays, and so
        # do one the release made and Dagster's.
        self.assertEqual(self.put_back(None, "2026-12-31T13:00:00Z"), {MEMBER: "member:6"})

    def test_nothing_deployed_since_or_one_that_did_not_start_is_a_failure(self) -> None:
        with self.assertRaisesRegex(SystemExit, "nothing to put back"):
            self.put_back([STAFF], "2026-12-31T13:00:00Z")
        with self.assertRaisesRegex(SystemExit, f"{MEMBER} did not start"):
            self.put_back(None, "2026-12-31T13:00:00Z", keeps=MEMBER)

    def test_a_service_that_never_stands_is_a_failure(self) -> None:
        def never(call: str, **_) -> dict:
            return {"services": [{"serviceName": MEMBER, "taskDefinition": "member:6", "deployments": [{}], "runningCount": 0, "desiredCount": 1}]}

        with mock.patch.object(service_back.time, "sleep"), self.assertRaisesRegex(SystemExit, "did not stand"):
            service_back.stand(never, [MEMBER])

    def test_the_runner_asks_the_command_line_the_same(self) -> None:
        module = load()
        with mock.patch.object(module.subprocess, "run", return_value=mock.Mock(stdout='{"services": []}')) as ran:
            self.assertEqual(module.ecs("describe_services", cluster="c", services=["a"]), {"services": []})
        command = ran.call_args.args[0]
        self.assertEqual(command[command.index("ecs"):], ["ecs", "describe-services", "--cli-input-json", '{"cluster": "c", "services": ["a"]}'])


class FakeBucket:
    """The records the applies left, as aws-stack.py writes them (test_aws_stack_script.py)."""

    def __init__(self, moves: list[tuple[str, str, str, str | None]]) -> None:
        self.kept = {}
        for commit, began, database, ended in moves:
            name = f"{aws_stack.contract()['says']['moves_prefix']}{began.replace(':', '')}-{commit}"
            self.kept[f"{name}.json"] = {"commit": commit, "began": began, "database": database}
            if ended:
                self.kept[f"{name}.done.json"] = {"ended": ended}

    def get_paginator(self, _call: str):
        return mock.Mock(paginate=lambda Bucket, Prefix, StartAfter: [{"Contents": [{"Key": key} for key in sorted(self.kept) if key > StartAfter]}])

    def get_object(self, Bucket: str, Key: str) -> dict:
        return {"Body": io.BytesIO(json.dumps(self.kept[Key]).encode())}


class WhatTheAppliesWroteDown(unittest.TestCase):
    OLD, FIRST, SECOND, THIRD = ("0" * 40, "1" * 40, "2" * 40, "3" * 40)
    MOVES = [(OLD, "2026-10-01T00:00:00Z", "a", "success"), (FIRST, "2026-12-30T01:00:00Z", "a", "success"), (SECOND, "2026-12-30T05:00:00Z", "b", "success"),
             (SECOND, "2026-12-31T03:00:00Z", "b", "success"), (THIRD, "2026-12-31T09:00:00Z", "b", None)]

    def left(self, commit: str, moves: list | None = None) -> str:
        return service_back.left(service_back.moves(FakeBucket(moves or self.MOVES), datetime.date(2026, 12, 31)), commit)

    def test_production_left_it_when_the_release_after_it_was_first_applied(self) -> None:
        # The third never said it ended: the services may have moved, so it counts as moved and never as gone back to.
        self.assertEqual(self.left(self.SECOND[:10]), "2026-12-31T09:00:00Z")
        # The daily apply applied the second again: the first of its applies is the one that moved the services.
        self.assertEqual(self.left(self.FIRST), "2026-12-30T05:00:00Z")

    def test_the_one_it_runs_and_an_unknown_one_are_refused_with_the_ones_there_are(self) -> None:
        for commit in (self.SECOND, self.OLD, "f" * 40):
            with self.assertRaisesRegex(SystemExit, "The newest first: 2222222222 1111111111$"):
                self.left(commit, self.MOVES[:4])
        with self.assertRaisesRegex(SystemExit, "none is written down"):
            self.left(self.FIRST, self.MOVES[:1])

    def test_a_release_that_never_met_this_database_is_refused(self) -> None:
        with self.assertRaisesRegex(SystemExit, "never tested"):
            self.left(self.FIRST, [*self.MOVES[:4], (self.THIRD, "2026-12-31T09:00:00Z", "c", "success")])


class TheReleaseItGoesBackTo(unittest.TestCase):
    MOVES = [("third", "T5", "failure"), ("second", "T4", "success"), ("second", "T3", "success"), ("first", "T2", "success"), ("zeroth", "T1", "success")]

    def left(self, commit: str, changed: str = "", moves: list | None = None) -> str:
        module = load()

        def run(*command: str, **_) -> str:
            self.asked = command
            return changed if "diff" in command else command[-1].removesuffix("^{commit}")

        with mock.patch.object(module.release_before, "applied_on_main", return_value=iter(moves or self.MOVES)), \
                mock.patch.object(module.release_before, "run", run):
            return module.left(commit)

    def test_production_left_it_when_the_release_after_it_was_first_applied(self) -> None:
        self.assertEqual(self.left("second"), "T5")
        # The daily apply applied the second again: the first of its applies is the one that moved the services.
        self.assertEqual(self.left("first", moves=self.MOVES[1:]), "T3")

    def test_the_one_it_runs_and_an_unknown_one_are_refused_with_the_ones_there_are(self) -> None:
        for commit in ("second", "never"):
            with self.assertRaisesRegex(SystemExit, "The newest first: second first zeroth"):
                self.left(commit, moves=self.MOVES[1:])

    def test_a_release_that_never_met_this_database_is_refused(self) -> None:
        self.assertEqual(self.left("first"), "T3")
        self.assertEqual(self.asked[:5], ("git", "diff", "--name-only", "second", "third"))
        with self.assertRaisesRegex(SystemExit, "never tested"):
            self.left("first", changed="a migration")


class TheWord(unittest.TestCase):
    def test_its_role_moves_the_services_that_answer_people_alone(self) -> None:
        role = aws_stack.statements("data.aws_iam_policy_document.say_back", aws_stack.STACK)
        self.assertEqual({action for each in role.values() for action in each["actions"] if not action.split(":")[1].startswith(("Describe", "Get", "List"))},
                         {"ecs:UpdateService"})
        self.assertEqual(role["PutTheServicesThatAnswerPeopleBack"]["resources"], "${local.say_services}")
        self.assertIn("/${aws_ecs_cluster.platform.name}/${local.project}-*", str(aws_stack.stack(aws_stack.STACK)["locals"]["say_services"]))

    def test_every_word_has_a_task_and_no_task_is_without_its_word(self) -> None:
        self.assertEqual(set(aws_stack.stack(aws_stack.STACK)["locals"]["say_tasks"]), set(aws_stack.contract()["says"]["words"]))

    def test_the_task_reads_what_the_word_takes(self) -> None:
        stack = aws_stack.stack(aws_stack.STACK)
        self.assertIn('entryPoint       = ["python", "orchestration/foundation_dagster/service_back.py"]',
                      stack["resource"]["aws_ecs_task_definition"]["say_back"]["container_definitions"])
        self.assertEqual(set(aws_stack.contract()["says"]["words"]["back"]["takes"]), {"to"})
        self.assertIn("[$states.input.to]", str(stack["locals"]["say_tasks"]))


class TheDefinitions(unittest.TestCase):
    def test_every_service_it_puts_back_keeps_the_definitions_it_ran(self) -> None:
        resources = aws_stack.stack()["resource"]
        kept = {name for name, definition in resources["aws_ecs_task_definition"].items() if definition.get("skip_destroy") is True}
        self.assertEqual(kept, set(resources["aws_ecs_service"]) - {"dagster", "code_server"})


if __name__ == "__main__":
    unittest.main()

"""The services go back to what they ran under a release before (scripts/deploy/service_back.py), here against a fake ECS."""

from __future__ import annotations

import importlib.util
import unittest
from unittest import mock

import aws_stack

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
    spec = importlib.util.spec_from_file_location("service_back", PATH)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class FakeEcs:
    """The answers of the calls service_back.py makes; `keeps`: a service whose new tasks do not start, which ECS keeps."""

    def __init__(self, module, keeps: str = "") -> None:
        self.keeps, self.runs, self.moved, self.module = keeps, dict(RUNS), {}, module

    def __call__(self, call: str, *arguments: str) -> dict:
        def value(name: str) -> str:
            return arguments[arguments.index(name) + 1]

        if call == "list-services":
            return {"serviceArns": [f"arn:service/cluster/{name}" for name in DEPLOYED]}
        if call == "list-service-deployments":
            since = self.module.datetime.datetime.fromisoformat(value("--created-at").removeprefix("after="))
            return {"serviceDeployments": [{"serviceDeploymentArn": f"{value('--service')}|{replaced}", "createdAt": at}
                                           for at, replaced in DEPLOYED[value("--service")] if self.module.datetime.datetime.fromisoformat(at) > since]}
        if call == "describe-service-deployments":
            replaced = value("--service-deployment-arns").split("|")[1]
            return {"serviceDeployments": [{"sourceServiceRevisions": [] if replaced == "None" else [{"arn": replaced}]}]}
        if call == "describe-service-revisions":
            return {"serviceRevisions": [{"taskDefinition": value("--service-revision-arns")}]}
        if call == "update-service":
            self.moved[value("--service")] = value("--task-definition")
            if value("--service") != self.keeps:
                self.runs[value("--service")] = value("--task-definition")
        if call == "describe-services":
            return {"services": [{"serviceName": name, "taskDefinition": self.runs[name]} for name in arguments[arguments.index("--services") + 1:]]}
        return {}


class TheServicesGoBack(unittest.TestCase):
    def setUp(self) -> None:
        self.module = load()

    def put_back(self, names: list[str] | None, since: str, **fake) -> dict:
        ecs = FakeEcs(self.module, **fake)
        with mock.patch.object(self.module, "ecs", ecs), mock.patch("builtins.print"):
            self.module.put_back(self.module.services() if names is None else names, since)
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


class TheDefinitions(unittest.TestCase):
    def test_every_service_it_puts_back_keeps_the_definitions_it_ran(self) -> None:
        resources = aws_stack.stack()["resource"]
        kept = {name for name, definition in resources["aws_ecs_task_definition"].items() if definition.get("skip_destroy") is True}
        self.assertEqual(kept, set(resources["aws_ecs_service"]) - {"dagster", "code_server"})


if __name__ == "__main__":
    unittest.main()

"""The production checks' role and runner, both the fixed layer's (infra/aws-ci-root check.tf and
check-runner.tf): the role main of perfectory-ops assumes, and the CodeBuild-hosted GitHub Actions runner its jobs run on
(owner 2026-12-15, W136; contract ci.check.runner)."""

from __future__ import annotations

import fnmatch
import json
import re
import unittest
from pathlib import Path

import test_aws_ci_identity as identity
from aws_stack import body, statements

PLATFORM = Path(__file__).resolve().parents[2]
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
BASE = PLATFORM / "infra" / "aws-base"
CI_STACK = PLATFORM / "infra" / "aws-ci"
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
RUNNER = CONTRACT["ci"]["check"]["runner"]


class TheRunner(unittest.TestCase):
    def test_it_is_the_smallest_arm_container_ephemeral_and_unprivileged(self) -> None:
        self.assertEqual(RUNNER["environment"], {"type": "ARM_CONTAINER", "compute_type": "BUILD_GENERAL1_SMALL",
                                                 "image": "aws/codebuild/amazonlinux-aarch64-standard:3.0"})
        project = body("aws_codebuild_project.check_runner", ROOT_STACK)
        [environment] = project["environment"]
        self.assertIs(environment["privileged_mode"], False)
        for key in ("vpc_config", "cache", "secondary_sources", "file_system_locations"):
            self.assertNotIn(key, project, key)
        self.assertEqual(project["artifacts"], [{"type": "NO_ARTIFACTS"}])
        # A build past a project's limit is refused and its job never picked up (2026-12-20); past the account's limit
        # it waits in CodeBuild's queue, and a queued build is gone after the timeout.
        self.assertNotIn("concurrent_build_limit", project)
        self.assertEqual(RUNNER["queued_timeout_minutes"], 60)
        # A project on a connection GitHub has not accepted yet would fail its webhook, so both follow the connection's
        # status. Never a precondition on it: one failed every pull request's ci-root plan while it was PENDING (12-15).
        webhook = body("aws_codebuild_webhook.check_runner", ROOT_STACK)
        for block in (project, webhook):
            self.assertEqual(block["count"], "${local.runner_connected ? 1 : 0}")
        self.assertNotIn("lifecycle", project)

    def test_it_builds_only_the_private_repositorys_prod_check_jobs(self) -> None:
        [source] = body("aws_codebuild_project.check_runner", ROOT_STACK)["source"]
        self.assertEqual(source["location"], "https://github.com/${local.ci.check.repository.full_name}.git")
        self.assertEqual(source["auth"], [{"type": "CODECONNECTIONS", "resource": "${aws_codeconnections_connection.check_runner.arn}"}])
        self.assertEqual(CONTRACT["ci"]["check"]["repository"]["full_name"], "perfectory-inc/perfectory-ops")
        webhook = body("aws_codebuild_webhook.check_runner", ROOT_STACK)
        self.assertNotIn("scope_configuration", webhook, "one repository, never the organization")
        [group] = webhook["filter_group"]
        self.assertEqual({f["type"]: f["pattern"] for f in group["filter"]},
                         {"EVENT": "WORKFLOW_JOB_QUEUED", "WORKFLOW_NAME": "^${local.runner.workflow}$"})
        self.assertEqual(RUNNER["workflow"], "prod-check")
        self.assertEqual(body("aws_codeconnections_connection.check_runner", ROOT_STACK)["provider_type"], "GitHub")

    def test_its_role_writes_its_build_log_and_uses_the_connection_and_nothing_else(self) -> None:
        granted = statements("data.aws_iam_policy_document.check_runner", ROOT_STACK)
        self.assertEqual({sid: (s["actions"], s["resources"]) for sid, s in granted.items()}, {
            "WriteItsBuildLog": (["logs:CreateLogStream", "logs:PutLogEvents"], ["${local.runner_log}:log-stream:*"]),
            "UseTheConnection": (["codeconnections:GetConnection", "codeconnections:GetConnectionToken"],
                                 ["${aws_codeconnections_connection.check_runner.arn}"]),
        })
        [trust] = statements("data.aws_iam_policy_document.check_runner_trust", ROOT_STACK).values()
        self.assertEqual(trust["principals"], [{"type": "Service", "identifiers": ["codebuild.amazonaws.com"]}])
        self.assertEqual({c["variable"]: c["values"] for c in trust["condition"]},
                         {"aws:SourceAccount": ["${local.account}"], "aws:SourceArn": ["${local.runner_project}"]})
        attached = body("aws_iam_role_policy_attachment.check_runner", ROOT_STACK)
        self.assertEqual((attached["role"], attached["policy_arn"]), ("${aws_iam_role.check_runner.name}", "${aws_iam_policy.check_runner.arn}"))

    def test_no_ci_role_may_change_start_or_take_the_token_of_the_runner(self) -> None:
        guard = statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)
        runner, log = guard["NeverTheCheckRunner"], guard["NeverTheCheckRunnersLog"]
        self.assertEqual((runner["effect"], runner["resources"]), ("Deny", ["*"]))
        writes_ = body("local.check_runner_writes", ROOT_STACK)
        for call in ("codebuild:CreateProject", "codebuild:UpdateProject", "codebuild:DeleteProject", "codebuild:CreateWebhook",
                     "codebuild:UpdateWebhook", "codebuild:StartBuild", "codebuild:ImportSourceCredentials"):
            self.assertTrue(any(fnmatch.fnmatchcase(call, action) for action in writes_), call)
        # Reads stay: the fixed layer's plan (aws-apply's ci-root job) reads them.
        for read in ("codebuild:BatchGetProjects", "codeconnections:GetConnection", "codeconnections:ListTagsForResource"):
            self.assertFalse(any(fnmatch.fnmatchcase(read, action) for action in writes_), read)
        self.assertEqual((log["effect"], log["resources"]), ("Deny", ["${local.runner_log}", "${local.runner_log}:*"]))
        # Both of the connection's service prefixes (codestar-connections is the older name of the same service).
        writes = body("local.check_runner_writes", ROOT_STACK)
        self.assertEqual(runner["actions"], "${local.check_runner_writes}")
        for prefix in ("codeconnections", "codestar-connections"):
            for call in ("CreateConnection", "UseConnection", "PassConnection", "GetConnectionToken", "UpdateConnectionInstallation"):
                self.assertTrue(any(fnmatch.fnmatchcase(f"{prefix}:{call}", action) for action in writes), f"{prefix}:{call}")
        # And every other workload role, whose policies a CI stack writes, all but the runner's own: nothing of the services
        # (no workload reads them), and the same of its log.
        boundary = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)
        for sid, held in (("NeverTheCheckRunner", runner), ("NeverTheCheckRunnersLog", log)):
            self.assertEqual((boundary[sid]["effect"], boundary[sid]["resources"]), (held["effect"], held["resources"]), sid)
            self.assertEqual(boundary[sid]["condition"], [{"test": "ArnNotEquals", "variable": "aws:PrincipalArn",
                                                           "values": ["arn:aws:iam::${local.account}:role${local.ci.root.path}${local.runner.role}"]}], sid)
        self.assertEqual(boundary["NeverTheCheckRunner"]["actions"], sorted({f"{action.split(':')[0]}:*" for action in writes}))
        self.assertEqual(boundary["NeverTheCheckRunnersLog"]["actions"], log["actions"])
        for call in ("logs:DeleteLogGroup", "logs:PutRetentionPolicy", "logs:PutLogEvents", "logs:CreateLogStream"):
            self.assertTrue(any(fnmatch.fnmatchcase(call, action) for action in body("local.check_runner_log_writes", ROOT_STACK)), call)

    def test_its_budget_alarms_at_the_owners_ten_dollars_and_it_is_removable(self) -> None:
        budget = RUNNER["budget"]
        self.assertEqual((budget["limit_usd"], budget["service"]), ("10", "CodeBuild"))
        self.assertTrue(RUNNER["removable"])
        made = body("aws_budgets_budget.check_runner", BASE)
        self.assertEqual((made["name"], made["time_unit"], made["budget_type"]),
                         ("${local.contract.ci.check.runner.budget.name}", "MONTHLY", "COST"))
        self.assertEqual(made["cost_filter"], [{"name": "Service", "values": ["${local.contract.ci.check.runner.budget.service}"]}])
        self.assertEqual({n["type"] for n in budget["notifications"]}, {"ACTUAL", "FORECASTED"})
        # The apply role keeps it, by name, beside the account's.
        grant = statements("data.aws_iam_policy_document.apply_watch", CI_STACK)["ManageTheBudget"]
        self.assertIn("local.contract.ci.check.runner.budget.name", json.dumps(grant["resources"]))

    def test_no_stack_ci_applies_makes_a_codebuild_project_or_a_connection(self) -> None:
        for stack_dir in sorted((PLATFORM / "infra").glob("aws*")):
            if stack_dir == ROOT_STACK or not stack_dir.is_dir():
                continue
            text = "".join(path.read_text(encoding="utf-8") for path in stack_dir.glob("*.tf"))
            self.assertIsNone(re.search(r'resource "aws_(codebuild|codeconnections|codestarconnections)_', text), stack_dir.name)



class TheCheckRole(unittest.TestCase):
    """the production checks' role, which main of the private operations repository assumes, can ever
    only start the check launcher and read its runs and the check's log (infra/aws-ci-root check.tf). That repository has no environment and no branch rule on GitHub Free, so this is held by the fixed
    layer, never by a merged change of infra/aws-ci."""

    def test_it_trusts_a_run_of_main_of_the_operations_repository_and_nothing_else(self) -> None:
        check, owner = identity.ci()["check"], identity.IDENTITY["owner"]
        values = identity.EachRoleTrustsOneSubject.trust(self, "data.aws_iam_policy_document.check_trust")
        self.assertEqual(values, [f"repo:{owner['login']}@{owner['id']}/perfectory-ops@1421644466:ref:refs/heads/main"])
        # The same organization as this repository, by its id (the subject is the immutable one, as this repository's).
        self.assertEqual(check["repository"]["full_name"], f"{owner['login']}/{check['repository']['name']}")
        role = body("aws_iam_role.check", ROOT_STACK)
        self.assertEqual((role["name"], role["path"], role["assume_role_policy"]),
                         ("${local.ci.check.role}", "${local.ci.path}", "${data.aws_iam_policy_document.check_trust.json}"))

    def test_its_guard_holds_it_to_starting_the_launcher_and_reading_the_result(self) -> None:
        guard = statements("data.aws_iam_policy_document.check_guard", ROOT_STACK)
        account, region, check = identity.contract()["account"]["id"], identity.contract()["region"], identity.ci()["check"]
        self.assertEqual({sid: each["effect"] for sid, each in guard.items()}, dict.fromkeys(guard, "Deny"))
        only = guard["OnlyStartACheckAndReadItsResult"]
        self.assertEqual(only["resources"], ["*"])
        # Reads, and starting the launcher. Never RunTask: its caller may override a container's command, environment
        # and roles, and IAM has no condition on an override (the launcher puts in only a declared check's name and
        # arguments), nor PassRole.
        self.assertEqual([action for action in only["not_actions"] if not identity.READ_VERB.match(action)], ["states:StartExecution"])
        for refused in ("ecs:RunTask", "ecs:StartTask", "iam:PassRole", "states:StartSyncExecution", "states:UpdateStateMachine"):
            self.assertFalse(any(fnmatch.fnmatchcase(refused, action) for action in only["not_actions"]), refused)
        self.assertEqual(identity.arns(guard["OnlyTheCheckLauncher"]["not_resources"], ROOT_STACK),
                         [f"arn:aws:states:{region}:{account}:stateMachine:{check['launcher']}"])
        self.assertEqual(identity.arns(guard["OnlyItsRuns"]["not_resources"], ROOT_STACK),
                         [f"arn:aws:states:{region}:{account}:execution:{check['launcher']}:*"])
        self.assertEqual(identity.arns(guard["OnlyTheChecksLog"]["not_resources"], ROOT_STACK),
                         [f"arn:aws:logs:{region}:{account}:log-group:{check['task']['log_group']}:log-stream:*"])
        # The guard stays on: this layer's policy on this layer's attachment, which the IAM pipeline role never detaches.
        policy = body("aws_iam_policy.check_guard", ROOT_STACK)
        self.assertEqual((policy["path"], policy["policy"]), ("${local.ci.root.path}", "${data.aws_iam_policy_document.check_guard.json}"))
        attached = body("aws_iam_role_policy_attachment.check_guard", ROOT_STACK)
        self.assertEqual((attached["role"], attached["policy_arn"]), ("${aws_iam_role.check.name}", "${aws_iam_policy.check_guard.arn}"))
        # The launcher and the task's roles are under the managed names, the only ones the apply role may make.
        for name in (check["launcher"], check["task"]["role"], check["task"]["execution_role"]):
            self.assertTrue(any(name.startswith(f"{prefix}-") for prefix in identity.ci()["managed_names"]), name)


if __name__ == "__main__":
    unittest.main()

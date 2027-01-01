"""The stack around the production checks (infra/aws check.tf, infra/aws-ci check.tf): which log groups the reader
may read, who names the reader policy and the checks' roles, and the sizes Fargate takes. What the launcher admits and each
role may do is infra/aws/tests'; what the runner itself does is test_aws_prod_check.py's.
"""

import importlib.util
import json
import sys
import unittest

import aws_stack
from aws_stack import body, statements
from foundation_dagster import alarm_checks
from test_aws_prod_check import CHECKS, CONTRACT, PLATFORM

_spec = importlib.util.spec_from_file_location("declared_definitions_for_prod_check",
                                               PLATFORM.parents[1] / "scripts/catalog/declared_definitions.py")
declared = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = declared
_spec.loader.exec_module(declared)
CI_STACK = PLATFORM / "infra" / "aws-ci"
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
STACK = PLATFORM / "infra" / "aws"
LAKEKEEPER = PLATFORM / "infra" / "aws-lakekeeper"


class TheLauncherFixesWhatRuns(unittest.TestCase):
    def test_the_task_runs_the_runner_and_the_contract_s_sizes_are_fargate_s(self):
        self.assertEqual(CHECKS["entry_point"][-1], "orchestration/foundation_dagster/prod_check.py")
        self.assertTrue((PLATFORM / CHECKS["entry_point"][-1]).is_file())
        fargate = {256: {512, 1024, 2048}, 512: set(range(1024, 4097, 1024)), 1024: set(range(2048, 8193, 1024)),
                   2048: set(range(4096, 16385, 1024)), 4096: set(range(8192, 30721, 1024))}
        for name, size in CHECKS["names"].items():
            self.assertIn(size["memory"], fargate.get(size["cpu"], set()), name)
        # The webserver listens where the checks look for it.
        self.assertIn(f'"-p", "{CHECKS["webserver_port"]}"', (STACK / "dagster.tf").read_text(encoding="utf-8"))

    def test_a_load_test_goes_out_by_https_alone_and_needs_no_browser(self):
        load = CHECKS["load"]
        self.assertIn(load["name"], CHECKS["names"])
        scenarios = json.loads((STACK.parents[1] / "config" / "load-test.contract.json").read_text(encoding="utf-8"))["scenarios"]
        self.assertEqual({scenario.get("egress", "public") for scenario in scenarios.values()}, {"public", "nat"})
        self.assertNotIn("browser", CONTRACT["checks"]["load"])
        self.assertFalse(any("playwright" in image for image in CONTRACT["images"]["mirrors"]))
        egress = [rule for rule in aws_stack.stack(STACK)["resource"]["aws_vpc_security_group_egress_rule"].values()
                  if rule["security_group_id"] == "${aws_security_group.load.id}"]
        self.assertEqual([(rule["from_port"], rule["to_port"]) for rule in egress], [(443, 443)])
        self.assertNotIn("aws_vpc_security_group_ingress_rule", {key for key, rule in aws_stack.stack(STACK)["resource"].items()
                                                                   if any(r.get("security_group_id") == "${aws_security_group.load.id}" for r in rule.values())})
        self.assertIn(load["name"], CONTRACT["network"]["egress"]["exceptions"])

    def test_the_launcher_s_role_runs_the_check_task_with_its_own_roles_only(self):
        role = statements("data.aws_iam_policy_document.check_launcher", STACK)
        self.assertEqual(role["RunTheCheckTask"]["resources"],
                         "${[for family in [local.contract.ci.check.task.family, local.contract.checks.load.family] : \"arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${family}:*\"]}")
        self.assertEqual(role["HandItItsRoles"]["resources"], ["${aws_iam_role.check.arn}", "${aws_iam_role.check_execution.arn}", "${aws_iam_role.load.arn}"])
        self.assertEqual(role["HandItItsRoles"]["condition"], [{"test": "StringEquals", "variable": "iam:PassedToService", "values": ["ecs-tasks.amazonaws.com"]}])


class TheReadsAreOneSet(unittest.TestCase):
    def test_the_reader_policy_reads_the_decided_logs_and_the_check_task_holds_it_alone(self):
        # Each log group by its exact name, of the services reader.reads names; every service that declares one is decided
        # (deny by default). The identity service's is read (coordinator 2026-12-21), its lines may name a person.
        lakekeeper = json.loads((PLATFORM / "config" / "lakekeeper-prod.contract.json").read_text(encoding="utf-8"))["name"]
        groups = declared.reader_log_groups(CONTRACT, lakekeeper)["log_groups"]
        for service in ("staff", "identity"):
            self.assertIn(CONTRACT[service]["service"]["log_group"], groups, service)
        for api in ("listing_api", "member_api", "data_api", "gongzzang_app"):
            self.assertIn(CONTRACT[api]["task"]["log_group"], groups, api)
        self.assertLessEqual({CONTRACT["dagster"]["log_group"], f"/{lakekeeper}"}, set(groups))
        reader = CONTRACT["reader"]
        for wrong in ({**reader, "reads": [name for name in reader["reads"] if name != "staff"]},  # undecided
                      {**reader, "withheld": [*reader["withheld"], "staff"]},  # both
                      {**reader, "withheld": ["identity_renamed"]}):  # no such block
            with self.subTest(wrong=wrong), self.assertRaises(declared.DefinitionError):
                declared.reader_log_groups({**CONTRACT, "reader": wrong}, lakekeeper)
        # The identity service's lines may name a person: the reader policy is the check task's role's alone.
        holders = sorted(name for name, attachment in aws_stack.stack(STACK)["resource"].get("aws_iam_role_policy_attachment", {}).items()
                         if attachment["policy_arn"] == "${aws_iam_policy.reader.arn}")
        self.assertEqual(holders, ["check_reader"])
        made = aws_stack.stack(STACK)["resource"]
        own = sorted(name for name, policy in made.get("aws_iam_role_policy", {}).items() if policy["role"] in ("${aws_iam_role.check.id}", "${aws_iam_role.check.name}"))
        self.assertEqual(own, ["check_alarm_drill", "check_catalog", "check_database_load", "check_r2_list"],
                         "the check task's role holds the reader policy and, of its own, its catalog client, the databases' load, "
                         "the vendor's checks alias and the drill's one alarm alone")
        # The drill sets the one alarm its policy names (infra/aws/tests).
        self.assertEqual(alarm_checks.DRILL_ALARM, "perfectory-platform-edge-probe-not-running")

    def test_the_private_repository_s_role_holds_what_its_guard_leaves_it(self):
        allowed = {action for statement in statements("data.aws_iam_policy_document.check", CI_STACK).values() for action in statement["actions"]}
        guard = statements("data.aws_iam_policy_document.check_guard", ROOT_STACK)["OnlyStartACheckAndReadItsResult"]
        self.assertEqual(allowed, set(guard["not_actions"]))
        self.assertEqual(body("aws_iam_role_policy.check", CI_STACK)["role"], "${local.ci.check.role}")


if __name__ == "__main__":
    unittest.main()

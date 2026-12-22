"""The stack around the production checks (infra/aws check.tf, infra/aws-ci check.tf): the launcher admits the declared
checks alone and overrides nothing but their name and arguments, the reader policy only reads, and each role holds only
its own. What the runner itself does is test_aws_prod_check.py's.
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
    def test_it_admits_the_declared_checks_and_puts_in_only_the_name_and_the_arguments(self):
        machine = body("aws_sfn_state_machine.check", STACK)
        self.assertEqual((machine["name"], machine["type"], machine["role_arn"]),
                         ("${local.contract.ci.check.launcher}", "STANDARD", "${aws_iam_role.check_launcher.arn}"))
        definition = machine["definition"]
        self.assertIn('QueryLanguage = "JSONata"', definition)
        self.assertIn("$states.input.check in ${jsonencode(keys(local.contract.checks.names))}", definition)
        self.assertIn('Resource = "arn:aws:states:::ecs:runTask.sync"', definition)
        self.assertIn("TaskDefinition           = aws_ecs_task_definition.check.arn", definition)
        self.assertIn('AssignPublicIp = "DISABLED"', definition)
        self.assertIn("SecurityGroups = [aws_security_group.check.id]", definition)
        self.assertIn('Command = "{% [$states.input.check, $states.input.args] %}"', definition)
        # Nothing else of a container or a task is overridden: no environment, no role, no other container.
        for never in ("Environment", "TaskRoleArn", "ExecutionRoleArn", "EnvironmentFiles", "EntryPoint", "LaunchType"):
            self.assertNotIn(never, definition, never)

    def test_the_task_runs_the_runner_and_the_contract_s_sizes_are_fargate_s(self):
        task = body("aws_ecs_task_definition.check", STACK)
        self.assertEqual((task["family"], task["task_role_arn"], task["execution_role_arn"]),
                         ("${local.contract.ci.check.task.family}", "${aws_iam_role.check.arn}", "${aws_iam_role.check_execution.arn}"))
        self.assertIn("entryPoint = local.contract.checks.entry_point", task["container_definitions"])
        self.assertIn("image      = var.dagster_image", task["container_definitions"])
        self.assertEqual(CHECKS["entry_point"][-1], "orchestration/foundation_dagster/prod_check.py")
        self.assertTrue((PLATFORM / CHECKS["entry_point"][-1]).is_file())
        fargate = {256: {512, 1024, 2048}, 512: set(range(1024, 4097, 1024)), 1024: set(range(2048, 8193, 1024)),
                   2048: set(range(4096, 16385, 1024)), 4096: set(range(8192, 30721, 1024))}
        for name, size in CHECKS["names"].items():
            self.assertIn(size["memory"], fargate.get(size["cpu"], set()), name)
        # The webserver listens where the checks look for it.
        self.assertIn(f'"-p", "{CHECKS["webserver_port"]}"', (STACK / "dagster.tf").read_text(encoding="utf-8"))

    def test_a_load_test_runs_each_instance_in_its_own_task_whose_role_only_puts_its_files(self):
        definition = body("aws_sfn_state_machine.check", STACK)["definition"]
        load = CHECKS["load"]
        self.assertIn(load["name"], CHECKS["names"])
        # The load test goes to its Map alone, and the Map only to the load task.
        self.assertIn("$states.input.check = '${local.contract.checks.load.name}'", definition)
        self.assertIn("$states.input.check != '${local.contract.checks.load.name}'", definition)
        self.assertRegex(definition, r'Type\s+= "Map"')
        # On demand (a run that cannot resume, as the lanes'), and an instance that fails is caught as its result.
        self.assertIn("CapacityProviderStrategy = [for each in local.contract.ecs.long_run_capacity_provider_strategy", definition)
        self.assertRegex(definition, r'Catch\s+= \[\{ ErrorEquals = \["States.ALL"\], Output = "\{% \$states.errorOutput %\}", Next = "AnInstanceThatFailed" \}\]')
        self.assertNotIn("ToleratedFailurePercentage", definition)
        self.assertIn("TaskDefinition           = aws_ecs_task_definition.load.arn", definition)
        self.assertIn("SecurityGroups = [aws_security_group.load.id]", definition)
        # In the public subnets with an address of its own, but a scenario whose egress is nat (the login's): in the
        # NAT's private subnet, out from the address the issuer's rate limit exempts (contract identity.rate_limit_reason).
        via_nat = "$parse($states.input.args).scenario in ${jsonencode(local.load_via_nat)}"
        self.assertIn(f'Subnets        = "{{% {via_nat} ? ${{jsonencode(local.egress_subnets)}} : ${{jsonencode([for subnet in aws_subnet.public : subnet.id])}} %}}"', definition)
        self.assertIn(f"AssignPublicIp = \"{{% {via_nat} ? 'DISABLED' : 'ENABLED' %}}\"", definition)
        scenarios = json.loads((STACK.parents[1] / "config" / "load-test.contract.json").read_text(encoding="utf-8"))["scenarios"]
        self.assertEqual([name for name, scenario in scenarios.items() if scenario.get("egress", "public") != "public"],
                         ["identity_steps", "login_page_steps"])
        self.assertEqual({scenario.get("egress", "public") for scenario in scenarios.values()}, {"public", "nat"})
        task = body("aws_ecs_task_definition.load", STACK)
        # Its role only puts its run's files under the results prefix.
        self.assertEqual(task["task_role_arn"], "${aws_iam_role.load.arn}")
        self.assertEqual(statements("data.aws_iam_policy_document.load", STACK)["PutItsRunsFiles"]["resources"],
                         ["${aws_s3_bucket.load_results.arn}/${local.load.results.prefix}*"])
        self.assertIn("days = local.load.results.expire_days", (STACK / "check.tf").read_text(encoding="utf-8"))
        # One container: no browser beside it (W139b: SwiftShader does not start the map's layers).
        self.assertEqual(task["container_definitions"].count("essential"), 1)
        self.assertNotIn("browser", CONTRACT["checks"]["load"])
        self.assertFalse(any("playwright" in image for image in CONTRACT["images"]["mirrors"]))
        self.assertIn("run       = \"{% $states.context.Execution.Name %}\"", definition)
        self.assertEqual((task["family"], task["execution_role_arn"]), ("${local.contract.checks.load.family}", "${aws_iam_role.check_execution.arn}"))
        self.assertRegex(task["container_definitions"], r"entryPoint\s+= local\.contract\.checks\.entry_point")
        self.assertIn("stopTimeout = local.contract.checks.load.stop_timeout_seconds", task["container_definitions"])
        self.assertEqual(body("aws_security_group.load", STACK)["name"], "${local.contract.checks.load.security_group}")
        egress = [rule for rule in aws_stack.stack(STACK)["resource"]["aws_vpc_security_group_egress_rule"].values()
                  if rule["security_group_id"] == "${aws_security_group.load.id}"]
        self.assertEqual([(rule["from_port"], rule["to_port"]) for rule in egress], [(443, 443)])
        self.assertNotIn("aws_vpc_security_group_ingress_rule", {key for key, rule in aws_stack.stack(STACK)["resource"].items()
                                                                   if any(r.get("security_group_id") == "${aws_security_group.load.id}" for r in rule.values())})
        self.assertIn(load["name"], CONTRACT["network"]["egress"]["exceptions"])

    def test_the_member_flow_is_walked_daily_and_by_an_apply_that_moves_it_and_a_day_without_a_pass_alarms(self):
        flow = CONTRACT["checks"]["member_flow"]
        self.assertIn(flow["memory"], {512: {1024, 2048, 3072, 4096}}[flow["cpu"]])
        schedule, alarm = body("aws_scheduler_schedule.member_flow", STACK), body("aws_cloudwatch_metric_alarm.member_flow", STACK)
        self.assertEqual(schedule["schedule_expression"], "${local.member_flow.schedule}")
        self.assertIn("local.member_flow_overrides", str(schedule["target"]))
        self.assertEqual((alarm["treat_missing_data"], alarm["evaluation_periods"], alarm["period"]), ("breaching", "${local.member_flow.silent_hours}", 3600))
        # A day and more, so the next day's walk is due before it tells.
        self.assertGreater(flow["silent_hours"], 24)
        self.assertIn('$.ended = \\"finished\\"', (STACK / "member-flow.tf").read_text(encoding="utf-8"))
        proof = body("terraform_data.member_flow_proof", STACK)
        moved = str(proof["triggers_replace"])
        for service in ("gongzzang", "listing_api", "member_api", "identity"):
            self.assertIn(f"aws_ecs_service.{service}", moved)
        self.assertNotIn("dagster", moved)
        role = statements("data.aws_iam_policy_document.member_flow_schedule", STACK)
        self.assertEqual(sorted(action for each in role.values() for action in each["actions"]), ["ecs:RunTask", "iam:PassRole"])

    def test_the_launcher_s_role_runs_the_check_task_with_its_own_roles_only(self):
        role = statements("data.aws_iam_policy_document.check_launcher", STACK)
        self.assertEqual(role["RunTheCheckTask"]["resources"],
                         "${[for family in [local.contract.ci.check.task.family, local.contract.checks.load.family] : \"arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${family}:*\"]}")
        self.assertEqual(role["HandItItsRoles"]["resources"], ["${aws_iam_role.check.arn}", "${aws_iam_role.check_execution.arn}", "${aws_iam_role.load.arn}"])
        self.assertEqual(role["HandItItsRoles"]["condition"], [{"test": "StringEquals", "variable": "iam:PassedToService", "values": ["ecs-tasks.amazonaws.com"]}])


class TheReadsAreOneSet(unittest.TestCase):
    def test_the_reader_policy_only_reads_and_the_check_task_holds_it_alone(self):
        reads = ("Describe", "Get", "List", "Filter", "Lookup", "StartQuery", "StopQuery")
        for sid, statement in statements("data.aws_iam_policy_document.reader", STACK).items():
            self.assertEqual(statement.get("effect", "Allow"), "Allow", sid)
            for action in statement["actions"]:
                self.assertTrue(action.split(":", 1)[1].startswith(reads), f"{sid}: {action}")
        self.assertEqual(body("aws_iam_policy.reader", STACK)["name"], "${local.contract.reader.policy}")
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
        attached = body("aws_iam_role_policy_attachment.check_reader", STACK)
        self.assertEqual((attached["role"], attached["policy_arn"]), ("${aws_iam_role.check.name}", "${aws_iam_policy.reader.arn}"))
        # The identity service's lines may name a person: the reader policy is the check task's role's alone.
        holders = sorted(name for name, attachment in aws_stack.stack(STACK)["resource"].get("aws_iam_role_policy_attachment", {}).items()
                         if attachment["policy_arn"] == "${aws_iam_policy.reader.arn}")
        self.assertEqual(holders, ["check_reader"])
        made = aws_stack.stack(STACK)["resource"]
        own = sorted(name for name, policy in made.get("aws_iam_role_policy", {}).items() if policy["role"] in ("${aws_iam_role.check.id}", "${aws_iam_role.check.name}"))
        self.assertEqual(own, ["check_alarm_drill", "check_catalog", "check_r2_list"],
                         "the check task's role holds the reader policy and, of its own, its catalog client, the vendor's checks alias "
                         "and the drill's one alarm alone")
        # The drill sets one alarm, named whole in the code and in the policy, and nothing in the shared reader policy writes.
        [allowed] = statements("data.aws_iam_policy_document.check_alarm_drill", STACK).values()
        self.assertEqual((allowed["actions"], allowed["resources"]),
                         (["cloudwatch:SetAlarmState"], ["${aws_cloudwatch_metric_alarm.edge_probe_silent.arn}"]))
        name = body("aws_cloudwatch_metric_alarm.edge_probe_silent", STACK)["alarm_name"]
        self.assertEqual(name.replace("${local.edge_probe_name}", "perfectory-platform-edge-probe"), alarm_checks.DRILL_ALARM)

    def test_the_private_repository_s_role_holds_what_its_guard_leaves_it(self):
        allowed = {action for statement in statements("data.aws_iam_policy_document.check", CI_STACK).values() for action in statement["actions"]}
        guard = statements("data.aws_iam_policy_document.check_guard", ROOT_STACK)["OnlyStartACheckAndReadItsResult"]
        self.assertEqual(allowed, set(guard["not_actions"]))
        self.assertEqual(body("aws_iam_role_policy.check", CI_STACK)["role"], "${local.ci.check.role}")


if __name__ == "__main__":
    unittest.main()

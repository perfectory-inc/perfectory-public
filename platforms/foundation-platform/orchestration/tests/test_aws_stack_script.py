"""scripts/deploy/aws-stack.py, the one way CI and the laptop plan and apply an AWS stack.

What it may show is the point: this repository is public and so are its workflow logs. A plan reaches the
terminal as addresses, actions and attribute NAMES only, never a value; each value read back from AWS is
masked in GitHub Actions before anything else prints; a variable already given in the environment is left to
OpenTofu; a variable nothing produces stops the run; the stack only SSO applies is refused in CI; the
newest release is the newest commit whose release run succeeded; a pull request keeps one
comment, edited in place; the merge queue validates without credentials; a fork's pull request is refused; and
the alarm names the stack, the commit and the run, nothing else. A stack with snapshot_before_apply snapshots its own database instance before a plan that changes it or runs work on
it is applied, and holds the snapshots this step made, and only those, to the newest few, deleting first.
"""

import hashlib
import importlib.util
import inspect
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest import mock

import aws_stack

ROOT = pathlib.Path(__file__).resolve().parents[4]
SCRIPT = ROOT / "scripts" / "deploy" / "aws-stack.py"
SECRET_VALUES = ["198.51.100.0/24", "owner@example.invalid", "T0SECRET00", "C0SECRET00", "hunter2"]


def scratch(test: unittest.TestCase) -> pathlib.Path:
    """A directory the test removes when it ends."""
    directory = pathlib.Path(tempfile.mkdtemp(prefix="aws-stack-test-"))
    test.addCleanup(shutil.rmtree, directory, True)
    return directory


def load():
    spec = importlib.util.spec_from_file_location("aws_stack_script", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    module.images.inputs.files(module.ROOT)  # git answers here, before a test answers for subprocess.run
    return module


def plan_with_values() -> dict:
    """A plan whose before and after carry values that must never be printed."""
    return {
        "resource_changes": [
            {"address": "aws_vpc.platform", "change": {"actions": ["update"],
             "before": {"cidr_block": "203.0.113.0/24", "tags": {"Name": "x"}}, "after": {"cidr_block": "198.51.100.0/24", "tags": {"Name": "x"}},
             "after_unknown": {}}},
            {"address": "aws_budgets_budget.monthly", "change": {"actions": ["update"],
             "before": {"notification": [{"subscriber_email_addresses": ["old@example.invalid"]}]},
             "after": {"notification": [{"subscriber_email_addresses": ["owner@example.invalid"]}]}, "after_unknown": {}}},
            {"address": "aws_ecs_task_definition.code_server[\"foundation-aws\"]", "change": {"actions": ["delete", "create"],
             "before": {"container_definitions": "hunter2"}, "after": {"container_definitions": "hunter3"}, "after_unknown": {"arn": True},
             "replace_paths": [["container_definitions"]]}},
            {"address": "aws_sns_topic.alarms", "change": {"actions": ["no-op"], "before": {}, "after": {}}},
            {"address": "data.aws_vpc.platform", "change": {"actions": ["read"], "before": None, "after": {}}},
            {"address": "aws_iam_role.lane[\"x\"]", "change": {"actions": ["create"], "before": None, "after": {"name": "hunter2"},
             "after_unknown": {"arn": True}}},
        ],
        "output_changes": {"vpc_id": {"actions": ["no-op"]}, "lane_roles": {"actions": ["update"]}},
    }


class APlanShowsNamesOnly(unittest.TestCase):
    def test_the_summary_names_addresses_actions_and_attributes_and_no_value(self) -> None:
        module = load()
        plan = plan_with_values()
        summary = module.render("platform", module.changes(plan), module.outputs_changing(plan))
        for value in SECRET_VALUES + ["203.0.113.0/24", "old@example.invalid", "hunter3"]:
            self.assertNotIn(value, summary)
        self.assertIn("| `aws_vpc.platform` | update | `cidr_block` |", summary)
        self.assertIn("| `aws_budgets_budget.monthly` | update | `notification` |", summary)
        self.assertIn("| `aws_ecs_task_definition.code_server[\"foundation-aws\"]` | replace | `container_definitions` |", summary)
        self.assertIn("1 to create, 2 to update, 1 to replace", summary)
        self.assertIn("Outputs that change: `lane_roles`", summary)
        self.assertNotIn("aws_sns_topic.alarms", summary)
        self.assertNotIn("data.aws_vpc.platform", summary)

    def test_an_empty_plan_says_so(self) -> None:
        module = load()
        self.assertEqual(module.render("ci", [], []), "#### `ci`: no changes\n")


def policy(characters: int) -> str:
    """An IAM policy document of `characters` characters as IAM counts them (no white space), pretty-printed."""
    head = {"Version": "2012-10-17", "Statement": [{"Effect": "Allow", "Action": "s3:GetObject", "Resource": ""}]}
    pad = characters - len(json.dumps(head, separators=(",", ":")))
    head["Statement"][0]["Resource"] = "a" * pad
    return json.dumps(head, indent=2)


LIMITS = json.loads((pathlib.Path(__file__).resolve().parents[2] / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))["ci"]["size_limits"]


def policy_change(address: str, attribute: str, document, actions=("update",), **after) -> dict:
    return {"address": address, "type": address.split(".")[0],
            "change": {"actions": list(actions), "after": None if document is None and actions == ("delete",) else {attribute: document, **after}}}


class APlanHoldsEveryPolicyUnderItsLimit(unittest.TestCase):
    """W128 2026-12-04: the CI apply role's one inline policy reached 10,835 characters and its SSO apply was refused
    (IAM: 10,240 all told). Every plan now measures what it would write, at the contract's share of each limit
    (ci.size_limits: an ECS task definition past 64 KiB three times, a Worker binding past 5 KB, 2026-12-21)."""

    def test_a_role_s_inline_policies_count_together(self) -> None:
        module = load()
        plan = {"resource_changes": [
            policy_change("aws_iam_role_policy.a", "policy", policy(5000), role="perfectory-ci-apply"),
            policy_change("aws_iam_role_policy.b", "policy", policy(4500), role="perfectory-ci-apply"),
            policy_change("aws_iam_role_policy.c", "policy", policy(5000), role="another"),
        ]}
        [found] = module.oversized(plan, LIMITS)
        self.assertIn("perfectory-ci-apply", found)
        self.assertIn("aws_iam_role_policy.a, aws_iam_role_policy.b", found)
        self.assertIn("9500 of 10240", found)

    def test_a_managed_policy_a_trust_and_a_key_policy_each_against_its_own_limit(self) -> None:
        module = load()
        self.assertEqual(module.oversized({"resource_changes": [
            policy_change("aws_iam_policy.ci[\"read\"]", "policy", policy(5500)),
            policy_change("aws_iam_role.apply", "assume_role_policy", policy(1600)),
            policy_change("aws_kms_key.parameters", "policy", policy(25000)),
        ]}, LIMITS), [])
        found = module.oversized({"resource_changes": [
            policy_change("aws_iam_policy.ci[\"read\"]", "policy", policy(5600)),
            policy_change("aws_iam_role.apply", "assume_role_policy", policy(1900)),
        ]}, LIMITS)
        self.assertEqual(len(found), 2, found)
        self.assertIn("5600 of 6144", found[0])
        # KMS counts the document as sent, white space and all (IAM would count 25,000 of this one).
        pretty = policy(25000) + " " * 2000
        self.assertEqual(len(module.oversized({"resource_changes": [policy_change("aws_kms_key.parameters", "policy", pretty)]}, LIMITS)), 1)

    def test_a_task_definition_a_function_s_environment_and_a_worker_s_binding_each_against_its_own_limit(self) -> None:
        module = load()
        containers = json.dumps([{"name": "c", "environment": [{"name": "BIG", "value": "x" * 54000}]}])
        [found] = module.oversized({"resource_changes": [policy_change("aws_ecs_task_definition.identity_config", "container_definitions", containers)]}, LIMITS)
        self.assertIn("of 65536", found)
        self.assertNotIn("xxxx", found)
        environment = [{"variables": {"A": "a" * 3000, "B": "b" * 400}}]
        [found] = module.oversized({"resource_changes": [policy_change("aws_lambda_function.vend", "environment", environment)]}, LIMITS)
        self.assertIn("3402 of 4096", found)
        bindings = [{"type": "plain_text", "name": "ROUTES", "text": "r" * 4200}, {"type": "json", "name": "SMALL", "json": {"a": 1}}]
        [found] = module.oversized({"resource_changes": [policy_change("cloudflare_workers_script.api_edge", "bindings", bindings)]}, LIMITS)
        self.assertIn("bindings ROUTES: 4200 of 5120", found)
        self.assertEqual(module.oversized({"resource_changes": [
            policy_change("aws_ecs_task_definition.small", "container_definitions", "[]"),
            policy_change("aws_lambda_function.none", "environment", []),
            policy_change("cloudflare_workers_script.none", "bindings", bindings[1:]),
        ]}, LIMITS), [])

    def test_the_limits_are_the_contract_s_one_table_and_a_plan_is_held_to_them(self) -> None:
        self.assertEqual(LIMITS["margin"], 0.8)
        # A managed policy keeps 90%: the fixed layer's ceiling sits at 89% and only SSO can split it.
        self.assertEqual(LIMITS["carriers"]["aws_iam_policy"]["margin"], 0.9)
        self.assertIn('oversized(plan, c["ci"]["size_limits"])', inspect.getsource(load().run))

    def test_what_the_plan_cannot_know_or_deletes_is_not_measured_and_no_content_is_printed(self) -> None:
        module = load()
        plan = {"resource_changes": [
            policy_change("aws_iam_policy.new", "policy", None),
            {"address": "aws_iam_role_policy.gone", "type": "aws_iam_role_policy", "change": {"actions": ["delete"], "after": None}},
        ]}
        self.assertEqual(module.oversized(plan, LIMITS), [])
        [found] = module.oversized({"resource_changes": [policy_change("aws_iam_policy.ci[\"read\"]", "policy", policy(6000))]}, LIMITS)
        self.assertNotIn("s3:GetObject", found)

    def test_a_role_holds_no_more_managed_policies_than_the_account_allows(self) -> None:
        module = load()

        def attach(address, role, arn, actions=("create",), before=None):
            return {"address": address, "type": "aws_iam_role_policy_attachment",
                    "change": {"actions": list(actions), "before": before, "after": {"role": role, "policy_arn": arn}}}

        held = [f"arn:aws:iam::aws:policy/p{i}" for i in range(9)]

        def answer(*args):
            if args[:2] == ("iam", "get-account-summary"):
                return json.dumps({"SummaryMap": {"AttachedPoliciesPerRoleQuota": 10}})
            return json.dumps({"AttachedPolicies": [{"PolicyArn": arn} for arn in held]})

        with mock.patch.object(module, "aws", side_effect=answer):
            self.assertEqual(module.over_attached({"resource_changes": [attach("a.one", "apply", None)]}), [])
            [found] = module.over_attached({"resource_changes": [attach("a.one", "apply", None), attach("a.two", "apply", None)]})
            self.assertIn("role apply: 11 managed policies of the account's 10", found)
            # A replaced attachment (detached, then attached again) takes no new slot.
            self.assertEqual(module.over_attached({"resource_changes": [
                attach("a.one", "apply", None), attach("a.two", "apply", None, ("delete", "create"), {"role": "apply", "policy_arn": held[0]}),
            ]}), [])
            # A role renamed is made again: IAM has none of the new name to ask about.
            asked = module.aws.call_count
            self.assertEqual(module.over_attached({"resource_changes": [
                {"address": "r", "type": "aws_iam_role", "change": {"actions": ["delete", "create"], "before": {"name": "old"}, "after": {"name": "new"}}},
                attach("a.one", "new", held[0], ("delete", "create"), {"role": "old", "policy_arn": held[0]}),
            ]}), [])
            self.assertEqual(module.aws.call_args_list[asked:], [mock.call("iam", "get-account-summary")])
        with mock.patch.object(module, "aws") as never:
            self.assertEqual(module.over_attached({"resource_changes": [policy_change("aws_iam_policy.x", "policy", policy(10))]}), [])
            never.assert_not_called()

    def test_every_plan_is_measured_before_anything_is_printed_or_applied(self) -> None:
        source = inspect.getsource(load().run)
        self.assertLess(source.index("oversized(plan, "), source.index("changes(plan)"))
        self.assertLess(source.index("over_attached(plan)"), source.index("changes(plan)"))


def change(address: str, actions: tuple, before: dict | None, after: dict | None = None) -> dict:
    return {"address": address, "type": re.search(r"(?:^|\.)((?:aws|terraform)_\w+)\.", address)[1], "change": {"actions": list(actions), "before": before, "after": after}}


class NoDeleteOfWhatRunningTasksHold(unittest.TestCase):
    """aws-apply 2026-12-10, three in a row: identity's ECS service took its Cloud Map registration off in the apply that
    deleted the name, its old tasks were still registered, and DeleteService failed with ResourceInUse."""

    NAME = "arn:aws:servicediscovery:region:000000000000:service/srv-example"

    def test_today_s_apply_is_refused_by_both_addresses_and_no_value(self) -> None:
        module = load()
        plan = {"resource_changes": [
            change("aws_service_discovery_service.identity", ("delete",), {"arn": self.NAME}),
            change("aws_ecs_service.identity", ("update",), {"service_registries": [{"registry_arn": self.NAME}]},
                   {"service_registries": []}),
            change("aws_ecs_service.staff", ("delete", "create"), {"service_registries": []}),
        ]}
        [found] = module.still_held(plan)
        self.assertIn("aws_service_discovery_service.identity", found)
        self.assertIn("aws_ecs_service.identity", found)
        self.assertNotIn(self.NAME, found)
        replaced = {"resource_changes": [dict(plan["resource_changes"][0], change={**plan["resource_changes"][0]["change"],
                                                                                   "actions": ["delete", "create"]}),
                                         *plan["resource_changes"][1:]]}
        self.assertEqual(len(module.still_held(replaced)), 1)

    def test_the_next_change_after_the_hold_came_off_and_a_holder_deleted_with_it_pass(self) -> None:
        module = load()
        self.assertEqual(module.still_held({"resource_changes": [
            change("aws_service_discovery_service.identity", ("delete",), {"arn": self.NAME}),
            change("aws_ecs_service.identity", ("no-op",), {"service_registries": []}, {"service_registries": []}),
        ]}), [])
        self.assertEqual(module.still_held({"resource_changes": [
            change("aws_service_discovery_service.identity", ("delete",), {"arn": self.NAME}),
            change("aws_ecs_service.identity", ("delete",), {"service_registries": [{"registry_arn": self.NAME}]}),
        ]}), [])
        self.assertEqual(module.still_held({"resource_changes": [
            change("aws_ecs_service.identity", ("update",), {"service_registries": [{"registry_arn": self.NAME}]},
                   {"service_registries": [{"registry_arn": self.NAME}]}),
        ]}), [])

    def test_every_plan_is_checked_before_anything_is_printed_or_applied(self) -> None:
        source = inspect.getsource(load().run)
        self.assertLess(source.index("still_held(plan)"), source.index("changes(plan)"))


class NoPlanTakesDownWhatProductionStandsOn(unittest.TestCase):
    def test_the_revert_of_a_move_is_refused(self) -> None:
        """The state holds the module's addresses, the reverted files the old ones: OpenTofu plans a delete and a create."""
        found = load().taken_down({"resource_changes": [
            change('module.service["listing"].aws_ecs_service.this', ("delete",), {"desired_count": 1}),
            change("aws_ecs_service.listing_api", ("create",), None),
            change('module.service["listing"].aws_iam_role.task', ("delete",), {"name": "listing"}),
            change("aws_iam_role.listing_api", ("create",), None, {"name": "listing"}),
        ]})
        self.assertEqual(found, ['module.service["listing"].aws_ecs_service.this runs 1 task(s)',
                                 'module.service["listing"].aws_iam_role.task is made again as aws_iam_role.listing_api'])

    def test_a_running_service_and_a_protected_database_are_not_replaced_either(self) -> None:
        self.assertEqual(len(load().taken_down({"resource_changes": [
            change("aws_ecs_service.staff", ("delete", "create"), {"desired_count": 1}, {"desired_count": 1}),
            change("aws_db_instance.platform", ("create", "delete"), {"deletion_protection": True}),
            change("aws_cognito_user_pool.machines", ("delete",), {"deletion_protection": "ACTIVE"}),
        ]})), 3)

    def test_a_count_or_a_protection_the_plan_does_not_say_stops_it(self) -> None:
        self.assertEqual(len(load().taken_down({"resource_changes": [
            change("aws_ecs_service.staff", ("delete",), {"desired_count": None}),
            change("aws_ecs_service.member", ("delete",), {}),
            change("aws_db_instance.platform", ("delete",), {"deletion_protection": None}),
        ]})), 3)

    def test_what_retires_in_order_and_an_ordinary_deploy_pass(self) -> None:
        self.assertEqual(load().taken_down({"resource_changes": [
            change("aws_ecs_service.old", ("delete",), {"desired_count": 0}),
            change("aws_db_instance.old", ("delete",), {"deletion_protection": False}),
            change('aws_iam_role.lane["gone"]', ("delete",), {"name": "lane-gone"}),
            change("aws_iam_role.renamed", ("delete", "create"), {"name": "a"}, {"name": "a"}),
            change("aws_ecs_task_definition.staff", ("delete", "create"), {"family": "staff"}, {"family": "staff"}),
            change("aws_ecs_service.staff", ("update",), {"desired_count": 1}, {"desired_count": 1}),
        ]}), [])

    def test_every_plan_is_checked_before_anything_is_printed_or_applied(self) -> None:
        source = inspect.getsource(load().run)
        self.assertLess(source.index("taken_down(plan)"), source.index("changes(plan)"))


class TheDailyRunLeavesTheServicesBack(unittest.TestCase):
    """A service that went back is drift: the state still says the definition its last apply gave it."""

    def test_a_service_on_another_definition_is_found_and_another_drift_is_not(self) -> None:
        def ran(address: str, before: dict, after: dict | None) -> dict:
            return change(address, ("update",), before, after)

        self.assertEqual(load().put_back({"resource_drift": [
            ran("aws_ecs_service.member_api", {"task_definition": "member:8"}, {"task_definition": "member:7"}),
            ran("aws_ecs_service.staff", {"task_definition": "staff:3", "desired_count": 1}, {"task_definition": "staff:3", "desired_count": 2}),
            ran("aws_ecs_service.gone", {"task_definition": "gone:1"}, None),
            ran("aws_iam_role.task", {"description": "a"}, {"description": "b"}),
        ]}), ["aws_ecs_service.member_api", "aws_ecs_service.gone"])
        self.assertEqual(load().put_back({"resource_changes": []}), [])

    def test_only_the_daily_apply_stops_for_it_and_before_it_applies(self) -> None:
        source = inspect.getsource(load().run)
        self.assertIn('if back and arguments.command == "apply" and os.environ.get("GITHUB_EVENT_NAME") == "schedule":', source)
        self.assertLess(source.index("put_back(plan)"), source.index("changes(plan)"))


class IamValidatesWhatThePlanSends(unittest.TestCase):
    """W131: every plan sends each policy document it creates or updates to IAM's own validator (Access Analyzer
    ValidatePolicy) and stops on an ERROR, the one generic check that replaces a guard per incident."""

    def test_documents_are_found_by_shape_at_any_depth_and_typed(self) -> None:
        module = load()
        plan = {"resource_changes": [
            policy_change("aws_iam_role.apply", "assume_role_policy", policy(300),
                          inline_policy=[{"name": "x", "policy": policy(200)}]),
            policy_change("aws_kms_key.parameters", "policy", policy(400), description="{not json"),
            policy_change("aws_iam_policy.unchanged", "policy", policy(100), actions=("no-op",)),
            policy_change("aws_iam_policy.new", "policy", policy(100), actions=("delete", "create")),
            policy_change("aws_iam_policy.unknown", "policy", None),
            {"address": "data.aws_iam_policy_document.x", "mode": "data", "type": "aws_iam_policy_document",
             "change": {"actions": ["read"], "after": {"json": policy(100)}}},
        ]}
        self.assertEqual([(where, kind) for where, kind, _ in module.sent_policies(plan)], [
            ("aws_iam_role.apply.assume_role_policy", "TRUST"),
            ("aws_iam_role.apply.inline_policy[0].policy", "IDENTITY_POLICY"),
            ("aws_kms_key.parameters.policy", "RESOURCE_POLICY"),
            ("aws_iam_policy.new.policy", "IDENTITY_POLICY"),
        ])

    def test_only_an_error_stops_the_plan_and_each_document_goes_as_its_type(self) -> None:
        module = load()
        sent = []

        def validate(*args: str) -> str:
            sent.append(args)
            findings = [{"findingType": "SECURITY_WARNING", "issueCode": "PASS_ROLE_WITH_STAR_IN_RESOURCE", "findingDetails": "w"}]
            if "aws_iam_policy" in args[-1]:
                findings.append({"findingType": "ERROR", "issueCode": "INVALID_ACTION", "findingDetails": "no such action"})
            return json.dumps({"findings": findings})

        plan = {"resource_changes": [
            policy_change("aws_iam_role.apply", "assume_role_policy", policy(300)),
            policy_change("aws_iam_policy.bad", "policy", json.dumps({"Statement": [], "Sid": "aws_iam_policy"})),
        ]}
        with mock.patch.object(module, "aws", side_effect=validate):
            self.assertEqual(module.invalid(plan, "ap-northeast-2"),
                             ["aws_iam_policy.bad.policy: INVALID_ACTION (no such action)"])
        trust = next(args for args in sent if "AWS::IAM::AssumeRolePolicyDocument" in args)
        self.assertEqual(trust[:6], ("accessanalyzer", "validate-policy", "--region", "ap-northeast-2", "--policy-type", "RESOURCE_POLICY"))
        self.assertIn("IDENTITY_POLICY", next(args for args in sent if args is not trust))
        with mock.patch.object(module, "aws") as never:
            self.assertEqual(module.invalid({"resource_changes": []}, "ap-northeast-2"), [])
        never.assert_not_called()

    def test_every_plan_is_validated_before_anything_is_printed_or_applied(self) -> None:
        source = inspect.getsource(load().run)
        self.assertLess(source.index("invalid(plan"), source.index("changes(plan)"))


class TheVariablesAreProducedNotTyped(unittest.TestCase):
    def setUp(self) -> None:
        self.module = load()
        self.contract = self.module.contract()

    def answers(self, *args, **_):
        name = " ".join(args[:2])
        if name == "budgets describe-notifications-for-budget":
            return json.dumps({"Notifications": [{"NotificationType": "ACTUAL"}, {"NotificationType": "FORECASTED"}]})
        if name == "budgets describe-subscribers-for-notification":
            return json.dumps({"Subscribers": [{"SubscriptionType": "EMAIL", "Address": "owner@example.invalid"},
                                               {"SubscriptionType": "SNS", "Address": "arn:aws:sns:x"}]})
        if name == "ec2 describe-vpcs":
            return json.dumps({"Vpcs": [{"CidrBlock": "198.51.100.0/24"}]})
        if name == "chatbot describe-slack-channel-configurations":
            return json.dumps({"SlackChannelConfigurations": [
                {"ConfigurationName": "other", "SlackTeamId": "TOTHER0000", "SlackChannelId": "COTHER0000"},
                {"ConfigurationName": self.contract["alarms"]["chatbot"]["configuration_name"], "SlackTeamId": "T0SECRET00", "SlackChannelId": "C0SECRET00"}]})
        raise AssertionError(name)

    def test_the_platform_s_inputs_are_read_back_and_masked_before_use(self) -> None:
        release = {"dagster_image": "i@sha256:" + "a" * 64, "dagster_service_image": "i@sha256:" + "b" * 64,
                   "maintenance_image": "i@sha256:" + "d" * 64, "runtime_image": "i@sha256:" + "c" * 64,
                   "raon_image": "i@sha256:" + "e" * 64, "console_image": "i@sha256:" + "f" * 64,
                   "identity_image": None, "tiles_image": "i@sha256:" + "0" * 64, "documents_image": None, "matching_image": None,
                   "gongzzang_web_image": "i@sha256:" + "1" * 64, "identity_config_image": None}
        services = {"member-api": "i@sha256:" + "2" * 64}
        out = io.StringIO()
        with mock.patch.object(self.module, "aws", side_effect=self.answers), mock.patch.object(self.module.images, "variables", return_value=release), \
                mock.patch.object(self.module.images, "digests", return_value=services), \
                mock.patch.object(self.module, "node_commit", return_value="2" * 40), \
                mock.patch.dict(os.environ, {"GITHUB_ACTIONS": "true"}, clear=False), redirect_stdout(out):
            stacks = [self.contract["ci"]["stacks"][name] for name in ("base", "platform")]
            for name in (*stacks[0]["variables"], *stacks[1]["variables"]):
                os.environ.pop(f"TF_VAR_{name}", None)
            base, values = (self.module.variables(self.contract, stack, "1" * 40) for stack in stacks)
        self.assertEqual(base["budget_alert_emails"], ["owner@example.invalid"])
        self.assertEqual((base["vpc_cidr"], base["slack_team_id"], base["slack_channel_id"]), ("198.51.100.0/24", "T0SECRET00", "C0SECRET00"))
        self.assertEqual(base["runtime_image"], release["runtime_image"])
        self.assertEqual({name: values[name] for name in release}, release)
        self.assertEqual(values["service_images"], services)
        self.assertEqual(values["source_commit"], "1" * 40)
        printed = out.getvalue().splitlines()
        self.assertEqual(sorted(printed), sorted(f"::add-mask::{value}" for value in ["owner@example.invalid", "198.51.100.0/24", "T0SECRET00", "C0SECRET00"]))

    def test_a_lakekeeper_stack_gets_its_environment_and_the_release_s_code_location(self) -> None:
        release = {"dagster_image": "i@sha256:" + "a" * 64, "dagster_service_image": "s", "runtime_image": "r"}
        with mock.patch.object(self.module.images, "variables", return_value=release):
            values = self.module.variables(self.contract, self.contract["ci"]["stacks"]["lakekeeper-prod"], "1" * 40)
        self.assertEqual(values, {"environment": "prod", "code_location_image": release["dagster_image"]})

    def test_a_variable_given_in_the_environment_is_left_to_opentofu(self) -> None:
        with mock.patch.object(self.module, "aws", side_effect=AssertionError("read back")), \
                mock.patch.dict(os.environ, {"TF_VAR_vpc_cidr": "x", "TF_VAR_budget_alert_emails": "[]", "TF_VAR_slack_team_id": "x",
                                             "TF_VAR_slack_channel_id": "x"}), \
                mock.patch.object(self.module.images, "variables", return_value={"dagster_image": "a", "dagster_service_image": "b",
                                                                       "maintenance_image": "m", "runtime_image": "c",
                                                                       "raon_image": "x", "console_image": "y",
                                                                       "identity_image": "z", "tiles_image": "t", "documents_image": "d",
                                                                       "matching_image": "n",
                                                                       "gongzzang_web_image": "w", "identity_config_image": "k"}), \
                mock.patch.object(self.module.images, "digests", return_value={}), \
                mock.patch.object(self.module, "node_commit", return_value="2" * 40):
            values = self.module.variables(self.contract, self.contract["ci"]["stacks"]["platform"], "1" * 40)
        self.assertEqual(sorted(values), ["ai_node_commit", "console_image", "dagster_image", "dagster_service_image", "documents_image",
                                          "gongzzang_web_image", "identity_config_image", "identity_image", "maintenance_image",
                                          "matching_image", "raon_image", "runtime_image", "service_images", "source_commit", "tiles_image"])
        self.assertEqual(values["ai_node_commit"], "2" * 40)

    def test_the_platform_stack_records_the_release_it_runs_so_an_older_one_applies_nothing(self) -> None:
        # 2026-12-21: a rerun of an old aws-apply run applied its old release (files and images), and identity went
        # back to a five-connection pool. The platform records the release, not its files' newest change: an older
        # release with the same files would still carry older images.
        stack = self.contract["ci"]["stacks"]["platform"]
        self.assertIn("source_commit", stack["variables"])
        with mock.patch.object(self.module.images, "variables", return_value={}), \
                mock.patch.object(self.module, "node_commit", return_value="2" * 40), \
                mock.patch.object(self.module, "last_change", side_effect=AssertionError("the files' newest change")), \
                mock.patch.dict(os.environ, {f"TF_VAR_{name}": "x" for name in stack["variables"] if name != "source_commit"}):
            os.environ.pop("TF_VAR_source_commit", None)
            self.assertEqual(self.module.variables(self.contract, stack, "3" * 40), {"source_commit": "3" * 40})
            with self.assertRaisesRegex(SystemExit, "--commit"):
                self.module.variables(self.contract, stack, None)
        main = (self.module.PLATFORM / "infra" / "aws" / "main.tf").read_text(encoding="utf-8")
        self.assertIn('output "source_commit" {\n  value = var.source_commit\n}', main)
        # The apply compares the record with this release in main's history, so its checkout holds that history.
        workflow = (self.module.ROOT / ".github" / "workflows" / "aws-apply.yml").read_text(encoding="utf-8")
        platform_job = workflow.split("aws-stack.py apply platform", 1)[0].rsplit("actions/checkout@", 1)[1]
        self.assertIn("fetch-depth: 0", platform_job)

    def test_the_ai_node_runs_the_newest_commit_that_changed_its_files(self) -> None:
        git = ["git", "-C", str(self.module.ROOT)]
        head = subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
        paths = [path.rstrip("/") for path in self.contract["ci"]["ai_node"]["sparse"]]
        expected = subprocess.run([*git, "log", "-1", "--format=%H", head, "--", *paths], capture_output=True, text=True,
                                  check=True).stdout.strip()
        self.assertRegex(expected, r"^[0-9a-f]{40}$")
        self.assertEqual(self.module.node_commit(self.contract, head), expected)

    def test_every_variable_the_contract_lists_has_a_producer(self) -> None:
        for name, stack in self.module.stacks(self.contract).items():
            for variable in stack["variables"]:
                self.assertTrue(variable in self.module.PRODUCERS or variable in self.module.RELEASE_VARIABLES
                                or variable in ("code_location_image", "service_images", self.module.COMMIT_VARIABLE),
                                f"{name}: nothing produces {variable}")

    def test_the_platform_stack_takes_every_release_image_it_declares(self) -> None:
        # 2026-12-08: identity.tf waited on var.identity_image, the record named it, and the apply never passed it on
        # (the stack's list and this script's both lacked it), so identity stayed undefined after a green apply.
        declared = set(re.findall(r'^variable "(\w+)"', "\n".join(
            path.read_text(encoding="utf-8") for path in (self.module.PLATFORM / "infra" / "aws").glob("*.tf")), re.M))
        listed = set(self.contract["ci"]["stacks"]["platform"]["variables"])
        self.assertEqual(sorted(declared & self.module.RELEASE_VARIABLES - listed), [])
        self.assertEqual(self.module.RELEASE_VARIABLES, set(self.module.images.VARIABLES))

    def test_an_sso_apply_of_layer_zero_names_layer_one_next(self) -> None:
        # 2026-12-09 (W133): ci-root applied, the ci job's run was queued, and every plan of ci-root was refused.
        self.assertIn("apply ci ", self.module.after_apply("ci-root"))
        self.assertIsNone(self.module.after_apply("ci"))
        self.assertIsNone(self.module.after_apply("platform"))

    def test_a_variable_nothing_produces_stops_the_run(self) -> None:
        stack = {"variables": ["something_new"]}
        with self.assertRaises(SystemExit) as raised:
            self.module.variables(self.contract, stack, None)
        self.assertIn("something_new", str(raised.exception))


class TheCiAppliesItsOwnPermissions(unittest.TestCase):
    """infra/aws-ci is applied in CI by the IAM pipeline role; after an apply that changed it the plan role
    plans every AWS stack, and if one fails the stack is applied as it was before its last change (D4)."""

    def setUp(self) -> None:
        self.module = load()

    def test_ci_applies_the_ci_stack_with_the_iam_pipeline_role(self) -> None:
        self.assertEqual(self.module.APPLIED_IN_CI, ("ci", "iam"))
        self.assertEqual(self.module.contract()["ci"]["stacks"]["ci"]["applied_by"], "iam")
        self.assertEqual([name for name, stack in self.module.stacks(self.module.contract()).items() if stack["applied_by"] == "iam"], ["ci"])

    def test_every_aws_stack_is_planned_the_fixed_layer_included_and_no_edge_stack(self) -> None:
        planned = []

        def plan(argv: list[str]) -> int:
            planned.append(argv[1])
            pathlib.Path(argv[argv.index("--summary") + 1]).write_text(f"#### `{argv[1]}`\n", encoding="utf-8")
            return 0

        work = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, work, True)
        with mock.patch.object(self.module, "main", side_effect=plan), mock.patch.object(self.module, "work_root", return_value=work):
            body, ok = self.module.plan_every_stack()
        contract = self.module.contract()
        self.assertTrue(ok)
        self.assertEqual(planned, [*contract["ci"]["stacks"], "ci-root"])
        self.assertFalse(set(planned) & set(contract["ci"]["cloudflare"]["stacks"]))
        self.assertIn("#### `ci-root`", body)

    def test_a_branch_plans_only_the_stacks_it_changed_since_it_left_main(self) -> None:
        module, planned = self.module, []

        def plan(argv: list[str]) -> int:
            planned.append(argv[1])
            pathlib.Path(argv[argv.index("--summary") + 1]).write_text("", encoding="utf-8")
            return 0

        def run(left: dict[str, str]) -> list[str]:
            planned.clear()
            with mock.patch.object(module, "main", side_effect=plan), mock.patch.object(module, "work_root", return_value=scratch(self)), \
                    mock.patch.object(module, "inputs_digest", side_effect=lambda c, name, *_: {"files": f"{name} now"}), \
                    mock.patch.object(module, "inputs_record", return_value=None), \
                    mock.patch.object(module, "read_where_the_branch_left", return_value=left), redirect_stdout(io.StringIO()):
                module.plan_every_stack("1" * 40, scoped=True)
            return list(planned)

        every = list(module.planned_stacks(module.contract()))
        self.assertEqual(run({name: f"{name} now" for name in every} | {"platform": "platform before"}), ["platform"])
        self.assertEqual(run({}), every, "a commit that cannot say what it read leaves every stack planned")

    def test_what_the_stacks_read_where_the_branch_left_main_is_asked_of_that_commit(self) -> None:
        repository = scratch(self)

        def git(*args: str) -> None:
            subprocess.run(["git", "-C", str(repository), "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args],
                           capture_output=True, check=True)

        def commit(says: str, generated: str) -> None:
            for path, text in (("scripts/catalog/declared_definitions.py",
                                f"import pathlib\npathlib.Path(__file__).with_name('generated').write_text('{generated}')\n"),
                               ("scripts/deploy/aws-stack.py", says)):
                (repository / path).parent.mkdir(parents=True, exist_ok=True)
                (repository / path).write_text(text, encoding="utf-8", newline="\n")
            git("add", "-A")
            git("commit", "-qm", generated)

        says = ("import json, pathlib\n"
                "print(json.dumps({'base': (pathlib.Path(__file__).parents[1] / 'catalog/generated').read_text()}))\n")
        git("init", "-q", "-b", "main")
        commit("raise SystemExit('older than the question')\n", "old")
        git("branch", "old")
        commit(says, "left")
        git("checkout", "-q", "-b", "w")
        commit(says, "branch")
        with mock.patch.object(self.module, "ROOT", repository), mock.patch.object(self.module, "work_root", return_value=scratch(self)), \
                redirect_stdout(io.StringIO()) as said:
            self.assertEqual(self.module.read_where_the_branch_left("main"), {"base": "left"})
            self.assertEqual(self.module.read_where_the_branch_left("old"), {})
        self.assertIn("every stack is planned", said.getvalue())

    def test_a_change_only_sso_applies_fails_the_branch_s_plan(self) -> None:
        def plan(argv: list[str]) -> int:
            pathlib.Path(argv[argv.index("--summary") + 1]).write_text(f"#### `{argv[1]}`\n", encoding="utf-8")
            return 3 if argv[1] == "ci-root" and "--require-no-changes" in argv else 0

        work = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, work, True)
        with mock.patch.object(self.module, "main", side_effect=plan) as planned, mock.patch.object(self.module, "work_root", return_value=work):
            body, ok = self.module.plan_every_stack(sso_empty=True)
        self.assertFalse(ok)
        self.assertIn("only an SSO apply", body)
        required = [call.args[0][1] for call in planned.call_args_list if "--require-no-changes" in call.args[0]]
        self.assertEqual(required, ["ci-root"])

    def test_the_self_check_fails_when_a_stack_does_not_plan(self) -> None:
        for ok, code in ((True, 0), (False, 1)):
            with mock.patch.object(self.module, "plan_every_stack", return_value=("names", ok)), redirect_stdout(io.StringIO()):
                self.assertEqual(self.module.main(["check-plans"]), code)

    def test_only_a_stack_the_iam_pipeline_applies_is_rolled_back(self) -> None:
        for name in ("platform", "ci-root"):
            with self.assertRaises(SystemExit) as raised:
                self.module.rollback(name, "1" * 40)
            self.assertIn("only a stack the IAM pipeline role applies", str(raised.exception), name)

    def test_the_rollback_applies_the_stack_as_it_was_before_its_last_change(self) -> None:
        work = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, work, True)
        git = ["git", "-C", str(work), "-c", "user.name=fixture", "-c", "user.email=fixture@example.invalid"]
        subprocess.run([*git[:3], "init", "-q"], check=True)
        stack = work / "platforms" / "foundation-platform" / "infra" / "aws-ci" / "main.tf"
        policy = work / "platforms" / "foundation-platform" / "infra" / "cdn" / "apply-policy.json"
        other = work / "platforms" / "foundation-platform" / "config" / "other.json"
        for path in (stack, policy, other):
            path.parent.mkdir(parents=True, exist_ok=True)
        commits = []
        for change in (("stack", "one"), ("other", "a"), ("stack", "two"), ("other", "b")):
            {"stack": stack, "other": other}[change[0]].write_text(change[1], encoding="utf-8")
            policy.write_text("{}", encoding="utf-8")
            subprocess.run([*git, "add", "-A"], check=True)
            subprocess.run([*git, "commit", "-q", "-m", "-".join(change)], check=True)
            commits.append(subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip())
        applied = {}

        def apply(argv: list[str]) -> int:
            tree = pathlib.Path(argv[argv.index("--tree") + 1])
            applied["argv"] = argv[:2]
            applied["stack"] = (tree / "platforms" / "foundation-platform" / "infra" / "aws-ci" / "main.tf").read_text(encoding="utf-8")
            return 0

        with mock.patch.object(self.module, "ROOT", work), mock.patch.object(self.module, "PLATFORM", work / "platforms" / "foundation-platform"), \
                mock.patch.object(self.module, "work_root", return_value=work / "work"), mock.patch.object(self.module, "main", side_effect=apply), \
                redirect_stdout(io.StringIO()):
            # The newest change to the stack's own files is the third commit: its parent, the second, is what was applied
            # before it (a later change elsewhere moves nothing).
            self.assertEqual(self.module.before_the_last_change(self.module.contract(), {"dir": "infra/aws-ci"}, commits[3]), commits[1])
            self.assertEqual(self.module.rollback("ci", commits[3]), 0)
        self.assertEqual(applied, {"argv": ["apply", "ci"], "stack": "one"})
        self.assertFalse((work / "work" / "rollback" / commits[1]).exists(), "the earlier files are removed after the apply")

    def history(self) -> tuple[pathlib.Path, list[str]]:
        """A repository whose infra/aws-ci changes in its first and third commits."""
        work = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, work, True)
        git = ["git", "-C", str(work), "-c", "user.name=fixture", "-c", "user.email=fixture@example.invalid"]
        subprocess.run([*git[:3], "init", "-q"], check=True)
        stack = work / "platforms" / "foundation-platform" / "infra" / "aws-ci" / "main.tf"
        policy = work / "platforms" / "foundation-platform" / "infra" / "cdn" / "apply-policy.json"
        other = work / "platforms" / "foundation-platform" / "config" / "other.json"
        for path in (stack, policy, other):
            path.parent.mkdir(parents=True, exist_ok=True)
        commits = []
        for change in (("stack", "one"), ("other", "a"), ("stack", "two"), ("other", "b")):
            {"stack": stack, "other": other}[change[0]].write_text(change[1], encoding="utf-8")
            policy.write_text("{}", encoding="utf-8")
            subprocess.run([*git, "add", "-A"], check=True)
            subprocess.run([*git, "commit", "-q", "-m", "-".join(change)], check=True)
            commits.append(subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip())
        return work, commits

    def test_a_release_older_than_the_applied_ci_stack_leaves_it_untouched(self) -> None:
        work, commits = self.history()
        with mock.patch.object(self.module, "ROOT", work), mock.patch.object(self.module, "PLATFORM", work / "platforms" / "foundation-platform"):
            # W133, 2026-12-09: the state recorded the newer files (the third commit); a run whose files are the first
            # applies nothing, and newer or the same files apply.
            self.assertEqual(self.module.source_verdict(commits[2], commits[0]), "skip")
            self.assertEqual(self.module.source_verdict(commits[0], commits[2]), "apply")
            self.assertEqual(self.module.source_verdict(commits[2], commits[2]), "apply")
            self.assertEqual(self.module.source_verdict(None, commits[0]), "apply")
            # A record this history does not hold is neither: it fails and names it, rather than skipping every run.
            with self.assertRaisesRegex(SystemExit, "f" * 40):
                self.module.source_verdict("f" * 40, commits[2])
            # What the stack records: the newest change to its files up to HEAD, not HEAD.
            self.assertEqual(self.module.source_commit(self.module.contract(), {"dir": "infra/aws-ci"}), commits[2])

    def test_a_rollback_by_another_run_leaves_an_older_record_and_the_next_run_applies(self) -> None:
        # W133, 2026-12-09: run 48198058181 rolled infra/aws-ci back after a newer apply; the next runs must read the
        # older record from the state and apply main's files again, not stand aside.
        work, commits = self.history()
        c = self.module.contract()
        state = {}

        def rolled_back(argv: list[str]) -> int:
            state["source"] = os.environ["TF_VAR_source_commit"]
            return 0

        with mock.patch.object(self.module, "ROOT", work), mock.patch.object(self.module, "PLATFORM", work / "platforms" / "foundation-platform"), \
                mock.patch.object(self.module, "work_root", return_value=work / "work"), mock.patch.object(self.module, "main", side_effect=rolled_back), \
                mock.patch.dict(os.environ, {}, clear=False), redirect_stdout(io.StringIO()):
            os.environ.pop("TF_VAR_source_commit", None)
            self.module.rollback("ci", commits[3], to=commits[1])
        self.assertEqual(state["source"], commits[1], "the rollback leaves the older record")

        output = work / "github-output"
        output.write_text("", encoding="utf-8")
        planned = []
        with mock.patch.object(self.module, "ROOT", work), mock.patch.object(self.module, "PLATFORM", work / "platforms" / "foundation-platform"), \
                mock.patch.object(self.module, "contract", return_value=c), mock.patch.object(self.module, "work_root", return_value=work / "work"), \
                mock.patch.object(self.module, "recorded_source", side_effect=lambda *args: state["source"]), \
                mock.patch.object(self.module, "tofu", return_value=0), mock.patch.object(self.module, "account_is_the_contract_s"), \
                mock.patch.object(self.module, "tofu_args", return_value=["tofu", "plan"]), \
                mock.patch.object(self.module, "tofu_plan", side_effect=lambda *args: planned.append(args) or (1, "stopped here")), \
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(output)}, clear=False), redirect_stdout(io.StringIO()) as said:
            os.environ.pop("TF_VAR_source_commit", None)
            with self.assertRaisesRegex(SystemExit, "tofu plan of ci failed"):
                self.module.main(["apply", "ci", "--github-output"])
        # The next run (HEAD the fourth commit, its files last changed in the third) plans to apply, over the older record.
        self.assertEqual(len(planned), 1, "the guard lets the apply through")
        self.assertNotIn("nothing is applied", said.getvalue())
        self.assertEqual(output.read_text(encoding="utf-8"), f"previous={commits[1]}\n")

    def test_the_guard_skips_the_apply_and_says_nothing_changed(self) -> None:
        work = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, work, True)
        output = work / "github-output"
        output.write_text("", encoding="utf-8")
        planned = []
        with mock.patch.object(self.module, "recorded_source", return_value="a" * 40), \
                mock.patch.object(self.module, "source_commit", return_value="b" * 40), \
                mock.patch.object(self.module, "source_verdict", return_value="skip"), \
                mock.patch.object(self.module, "tofu", return_value=0), \
                mock.patch.object(self.module, "tofu_plan", side_effect=lambda *args: planned.append(args) or (0, "")), \
                mock.patch.object(self.module, "account_is_the_contract_s"), mock.patch.object(self.module, "work_root", return_value=work), \
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(output)}), redirect_stdout(io.StringIO()) as said:
            self.assertEqual(self.module.main(["apply", "ci", "--github-output"]), 0)
        self.assertEqual(planned, [], "nothing is planned or applied")
        self.assertIn("older, so nothing is applied", said.getvalue())
        self.assertEqual(output.read_text(encoding="utf-8"), f"previous={'a' * 40}\nchanges=false\nchanged=[]\n")

    def test_the_rollback_returns_to_what_was_last_applied(self) -> None:
        work, commits = self.history()
        applied = {}

        def apply(argv: list[str]) -> int:
            tree = pathlib.Path(argv[argv.index("--tree") + 1])
            applied["argv"] = argv[:2] + argv[-1:]
            applied["stack"] = (tree / "platforms" / "foundation-platform" / "infra" / "aws-ci" / "main.tf").read_text(encoding="utf-8")
            applied["source"] = os.environ.get("TF_VAR_source_commit")
            return 0

        with mock.patch.object(self.module, "ROOT", work), mock.patch.object(self.module, "PLATFORM", work / "platforms" / "foundation-platform"), \
                mock.patch.object(self.module, "work_root", return_value=work / "work"), mock.patch.object(self.module, "main", side_effect=apply), \
                mock.patch.dict(os.environ, {}, clear=False), redirect_stdout(io.StringIO()):
            os.environ.pop("TF_VAR_source_commit", None)
            self.assertEqual(self.module.rollback("ci", commits[3], to=commits[1]), 0)
            self.assertNotIn("TF_VAR_source_commit", os.environ, "the record is set for the rollback's apply alone")
        # The guard stands aside (--rollback) and the state records the commit it returned to.
        self.assertEqual(applied, {"argv": ["apply", "ci", "--rollback"], "stack": "one", "source": commits[1]})


class RefusalsAndTheNewestRelease(unittest.TestCase):
    def test_ci_never_applies_the_stacks_only_sso_applies(self) -> None:
        # The CI identity's fixed layer (ci.root) alone.
        module = load()
        sso = [name for name, stack in module.stacks(module.contract()).items() if stack["applied_by"] == "sso"]
        self.assertEqual(sso, ["ci-root", "mail-root", "cloudflare-tokens"])
        self.assertEqual(module.stacks(module.contract())["ci-root"]["dir"], module.contract()["ci"]["root"]["dir"])
        # W130c: the SES SMTP user's key, in a state only the SSO roles decrypt: no CI role plans it either.
        self.assertEqual(module.stacks(module.contract())["mail-root"]["dir"], module.contract()["identity"]["smtp"]["dir"])
        self.assertTrue(module.stacks(module.contract())["mail-root"]["unplanned_by_ci"])
        for name in sso:
            with mock.patch.dict(os.environ, {"GITHUB_ACTIONS": "true"}), self.assertRaises(SystemExit) as raised:
                module.main(["apply", name])
            self.assertIn("SSO", str(raised.exception), name)

    def test_an_apply_on_windows_ends_without_the_posix_memory_peak(self) -> None:
        # W123k: the laptop's SSO apply succeeded, then `import resource` (POSIX only) crashed it.
        with mock.patch.dict("sys.modules", {"resource": None}), redirect_stdout(io.StringIO()) as printed:
            load().memory_peak("ci")
        self.assertEqual(printed.getvalue(), "")

    def test_an_unknown_stack_is_refused(self) -> None:
        with self.assertRaises(SystemExit) as raised:
            load().main(["plan", "nowhere"])
        self.assertIn("nowhere", str(raised.exception))

    def test_an_apply_names_no_image_the_registry_lacks(self) -> None:
        module = load()
        values = {"dagster_image": "x", "console_image": "x", "service_images": {"member-api": "x"}, "alarm_email": "x"}
        with mock.patch.object(module, "account_is_the_contract_s"), mock.patch.object(module, "work_root", return_value=scratch(self)), \
                mock.patch.object(module, "variables", return_value=values), mock.patch.object(module, "inputs_digest", return_value=None), \
                mock.patch.object(module.images, "held", side_effect=lambda name, _: None if name in ("code-location", "member-api") else "sha256:x") as held, \
                mock.patch.object(module, "tofu", side_effect=RuntimeError("went on")):
            with self.assertRaises(SystemExit) as raised:
                module.main(["apply", "platform", "--commit", "1" * 40])
            for lacking in ("code-location", "member-api"):
                self.assertIn(module.images.reference(lacking), str(raised.exception))
            self.assertNotIn("console", str(raised.exception))
            self.assertEqual(sorted(call.args[0] for call in held.call_args_list), ["code-location", "console", "member-api"])
            # A branch plans the images it has not built.
            with self.assertRaisesRegex(RuntimeError, "went on"):
                module.main(["plan", "platform", "--commit", "1" * 40])

    def test_the_wrong_account_stops_before_anything_else(self) -> None:
        module = load()
        with mock.patch.object(module, "aws", return_value=json.dumps({"Account": "286958704196"})), \
                mock.patch.object(module, "variables", side_effect=AssertionError("went on")), self.assertRaises(SystemExit) as raised:
            module.main(["plan", "platform", "--commit", "1" * 40])
        self.assertIn("286958704196", str(raised.exception))

    def test_newest_is_the_newest_release_that_is_head_or_older(self) -> None:
        module = load()
        released = ["3" * 40, "2" * 40, "1" * 40]

        def answer(command, **_):
            if command[0] == "gh":
                return mock.Mock(returncode=0, stdout="\n".join(released))
            return mock.Mock(returncode=1 if released[0] in command else 0)

        with mock.patch.object(module.subprocess, "run", side_effect=answer):
            self.assertEqual(module.newest("HEAD"), released[1])


class TheReleaseAnApplyRunApplies(unittest.TestCase):
    """Every run applies the newest release, whichever release build started it
    and however it ended, and only when that release carries the workflow that runs it. 2026-12-02 02:42Z: a failed
    build's run replaced the waiting run of 342ebf86 and applied nothing. 03:13Z: release 9ceef878 finished late under
    e5ddb8ab's workflow, whose jobs asked 9ceef878's scripts for a flag and a contract key they did not have; every
    stack after the canary was skipped."""

    def setUp(self) -> None:
        self.module = load()
        self.work = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.work, True)
        git = ["git", "-C", str(self.work), "-c", "user.name=fixture", "-c", "user.email=fixture@example.invalid"]
        subprocess.run([*git[:3], "init", "-q"], check=True)
        self.commits = []
        for workflow, script in (("one", "one"), ("one", "two"), ("two", "two")):
            (self.work / "workflow.yml").write_text(workflow, encoding="utf-8")
            (self.work / "script.py").write_text(script, encoding="utf-8")
            subprocess.run([*git, "add", "-A"], check=True)
            subprocess.run([*git, "commit", "-q", "-m", f"{workflow} {script}"], check=True)
            self.commits.append(subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip())

    def choose(self, newest: str, ref: str = "HEAD") -> str | None:
        with mock.patch.object(self.module, "ROOT", self.work), mock.patch.object(self.module, "newest", return_value=newest), \
                redirect_stderr(io.StringIO()) as said:
            chosen = self.module.target(ref, "workflow.yml")
        self.said = said.getvalue()
        return chosen

    def test_the_newest_release_that_carries_the_workflow_applies(self) -> None:
        self.assertEqual(self.choose(self.commits[2]), self.commits[2])

    def test_a_release_older_than_the_workflow_applies_nothing(self) -> None:
        self.assertIsNone(self.choose(self.commits[1]))
        self.assertIn("predates", self.said)

    def test_only_the_workflow_matters_not_the_other_files(self) -> None:
        # The scripts changed between the first and second commit, the workflow did not: a release is its own code.
        self.assertEqual(self.choose(self.commits[0], ref=self.commits[1]), self.commits[0])

    def test_the_front_gets_the_release_the_services_run(self) -> None:
        # The newest one's services were not applied, so its front is not either.
        moves = iter([(self.commits[1], "", "failure"), (self.commits[0], "", "success")])
        with mock.patch.object(self.module, "EDGE_WORKFLOW", "workflow.yml"), \
                mock.patch.object(self.module.release_before, "applied_on_main", return_value=moves):
            self.assertEqual(self.choose(self.commits[1], ref=self.commits[1]), self.commits[0])

    def test_no_run_can_strand_a_release(self) -> None:
        # Whichever succeeded release build started the run, it applies the newest release: a run that replaced the
        # waiting run of the newest release applies that release in its place. A build that did not succeed published no
        # release and starts a run that waits in a group of its own and runs nothing, so it
        # never replaces a waiting apply (2026-12-21: cancelled builds re-applied an older failing release each time).
        self.assertNotIn("released", inspect.signature(self.module.target).parameters)
        workflow = aws_stack.yaml_file(ROOT / ".github" / "workflows" / "aws-apply.yml")
        self.assertEqual(workflow["jobs"]["target"]["if"], "${{ github.ref == 'refs/heads/main' && !inputs.back_to && (github.event_name != 'workflow_run' || github.event.workflow_run.conclusion == 'success') }}")
        self.assertIn("-unbuilt", workflow["concurrency"]["group"])

    def test_releases_of_main_coalesce_and_the_running_one_finishes(self) -> None:
        concurrency = aws_stack.yaml_file(ROOT / ".github" / "workflows" / "release.yml")["concurrency"]
        self.assertEqual(concurrency["group"], "${{ github.workflow }}-${{ github.ref }}")
        self.assertEqual(concurrency["cancel-in-progress"], "${{ github.event_name == 'pull_request' }}")

    def test_the_workflow_asks_the_script_and_the_workflow_is_in_the_release_scope(self) -> None:
        workflow = (ROOT / ".github" / "workflows" / "aws-apply.yml").read_text(encoding="utf-8")
        self.assertIn("aws-stack.py target --ref HEAD --workflow .github/workflows/aws-apply.yml", workflow)
        scope = json.loads((ROOT / "tools" / "ci" / "change-scope.json").read_text(encoding="utf-8"))
        self.assertIn(".github/workflows/aws-apply.yml", scope["path_sets"]["foundation"])


class ThePresubmitAndTheAlarm(unittest.TestCase):
    def test_outside_a_worker_branch_every_stack_is_validated_without_credentials(self) -> None:
        module = load()
        for event, ref in (("schedule", "refs/heads/main"), ("push", "refs/heads/main"), ("workflow_dispatch", "refs/heads/w/x")):
            with self.subTest(event=event, ref=ref), mock.patch.dict(os.environ, {"GITHUB_EVENT_NAME": event, "GITHUB_REF": ref}), \
                    mock.patch.object(module, "validate_every_stack", return_value=True) as validate, \
                    mock.patch.object(module, "plan_every_stack", side_effect=AssertionError("planned")), redirect_stdout(io.StringIO()):
                self.assertEqual(module.main(["presubmit"]), 0)
                validate.assert_called_once()

    def test_a_worker_branch_plans_every_stack_and_a_failed_plan_fails_the_push(self) -> None:
        module = load()
        summary = scratch(self) / "summary.md"
        with mock.patch.dict(os.environ, {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/w/t2", "AWS_ACCESS_KEY_ID": "plan",
                                          "GITHUB_STEP_SUMMARY": str(summary)}), \
                mock.patch.object(module, "plan_every_stack", return_value=("plans", False)) as plan, \
                mock.patch.object(module, "validate_every_stack", return_value=True), redirect_stdout(io.StringIO()):
            self.assertEqual(module.main(["presubmit"]), 1, "a plan that fails keeps the change out of main")
        plan.assert_called_once_with(sso_empty=True, scoped=True)
        self.assertIn("plans", summary.read_text(encoding="utf-8"))

    def test_the_launch_gate_s_merge_queue_group_plans_like_a_worker_branch(self) -> None:
        module = load()
        ref = "refs/heads/gh-readonly-queue/main/pr-1-" + "b" * 40
        with mock.patch.dict(os.environ, {"GITHUB_EVENT_NAME": "merge_group", "GITHUB_REF": ref, "AWS_ACCESS_KEY_ID": "plan"}), \
                mock.patch.object(module, "plan_every_stack", return_value=("plans", True)) as plan, \
                mock.patch.object(module, "validate_every_stack", return_value=True), redirect_stdout(io.StringIO()):
            self.assertEqual(module.main(["presubmit"]), 0)
        plan.assert_called_once_with(sso_empty=True, scoped=True)

    def test_the_roots_no_stack_names_are_validated_and_their_tests_run(self) -> None:
        module = load()
        roots = module.task_roots()
        self.assertIn("infra/identity-zitadel", roots)
        self.assertFalse({stack["dir"] for stack in module.stacks(module.contract()).values()} & set(roots))
        self.assertTrue(list((module.PLATFORM / "infra" / "identity-zitadel" / "tests").glob("*.tftest.hcl")))
        calls = []

        def tofu(directory, env, command, *args, inputs, stdout=None):
            calls.append((str(directory.relative_to(module.PLATFORM)).replace("\\", "/"), command))
            return 0

        with mock.patch.object(module, "tofu", side_effect=tofu), mock.patch.object(module, "work_root", return_value=scratch(self)), \
                redirect_stdout(io.StringIO()):
            self.assertTrue(module.validate_every_stack(edge_only=True))
        with mock.patch.object(module, "tofu", side_effect=lambda _d, _e, command, *_a, **_k: int(command == "fmt")), \
                mock.patch.object(module, "work_root", return_value=scratch(self)), redirect_stdout(io.StringIO()):
            self.assertFalse(module.validate_every_stack(edge_only=True))
        self.assertIn(("infra", "fmt"), calls)
        self.assertIn(("infra/identity-zitadel", "validate"), calls)
        # Every root with tests has them run on a worker branch, one it plans too: a plan runs none.
        with_tests = {file.parent.parent.relative_to(module.PLATFORM).as_posix()
                      for file in module.PLATFORM.glob("infra/**/*.tftest.hcl")}
        self.assertLessEqual({"infra/identity-zitadel", "infra/aws-ci-root"}, with_tests)
        self.assertEqual({directory for directory, command in calls if command == "test"}, with_tests)
        planned = {stack["dir"] for stack in module.stacks(module.contract()).values() if not stack.get("edge")}
        self.assertEqual({directory for directory, command in calls if command == "validate"} & planned, with_tests & planned)

    def test_an_edge_stack_with_a_size_limited_resource_holds_it_on_a_branch(self) -> None:
        # A branch cannot plan an edge stack (its state holds secrets): a mocked plan in its size test reads the limit.
        module = load()
        limits = module.contract()["ci"]["size_limits"]
        held = []
        for stack in module.contract()["ci"]["cloudflare"]["stacks"].values():
            directory = module.PLATFORM / stack["dir"]
            code = "".join(path.read_text(encoding="utf-8") for path in directory.glob("*.tf"))
            for kind, carrier in limits["carriers"].items():
                if kind.startswith("cloudflare_") and f'resource "{kind}"' in code:
                    test = (directory / "tests" / "size-limits.tftest.hcl").read_text(encoding="utf-8")
                    self.assertIn(f"ci.size_limits.carriers.{kind}", test)
                    self.assertNotIn(str(carrier["limit"]), test, "the limit is the contract's alone")
                    held.append(stack["dir"])
        self.assertEqual(held, ["infra/identity-edge"])

    def test_a_worker_branch_without_the_plan_role_is_refused(self) -> None:
        module = load()
        with mock.patch.dict(os.environ, {"GITHUB_EVENT_NAME": "push", "GITHUB_REF": "refs/heads/w/t2"}), self.assertRaises(SystemExit) as raised:
            os.environ.pop("AWS_ACCESS_KEY_ID", None)
            module.main(["presubmit"])
        self.assertIn("refs/heads/w/*", str(raised.exception))

    def test_the_alarm_names_the_stack_the_commit_and_the_run_only(self) -> None:
        module = load()
        with mock.patch.object(module, "aws", return_value="{}") as aws, redirect_stdout(io.StringIO()):
            module.main(["notify", "platform", "--commit", "a" * 40, "--run", "https://github.com/o/r/actions/runs/1"])
        args = aws.call_args.args
        contract = module.contract()
        self.assertEqual(args[:2], ("sns", "publish"))
        self.assertIn(f"arn:aws:sns:{contract['region']}:{contract['account']['id']}:{contract['alarms']['topic']}", args)
        message = json.loads(args[args.index("--message") + 1])
        self.assertEqual((message["version"], message["source"]), ("1.0", "custom"))
        self.assertEqual(set(message["content"]), {"textType", "title", "description"})
        self.assertEqual(message["content"]["description"], "`platform` at `aaaaaaaaaaaa` did not finish in CI. https://github.com/o/r/actions/runs/1")


class TheSnapshotBeforeAnApply(unittest.TestCase):
    """the snapshot before a Lakekeeper prod apply."""

    def run_apply(self, module, stack, changes=()):
        calls = []

        def tofu(_, __, *args, inputs, stdout=None):
            calls.append(tuple(module.tofu_args(*args, inputs=inputs)))
            return 0

        def tofu_plan(_, __, ___, command):
            calls.append(tuple(command))
            return 2, ""

        shown = mock.Mock(returncode=0, stdout=json.dumps({"resource_changes": [
            {"address": address, "change": {"actions": ["delete", "create"], "before": {}, "after": {}}} for address in changes],
            "output_changes": {}}))
        with mock.patch.object(module, "account_is_the_contract_s"), mock.patch.object(module, "variables", return_value={}), \
                mock.patch.object(module, "tofu", side_effect=tofu), mock.patch.object(module, "tofu_plan", side_effect=tofu_plan), \
                mock.patch.object(module, "snapshot", side_effect=lambda *a: calls.append(("snapshot", *a[3:]))), \
                mock.patch.object(module, "apply", side_effect=lambda *a: calls.append(("apply",)) or 0), \
                mock.patch.object(module.subprocess, "run", side_effect=lambda command, **_: calls.append(("run", *command)) or shown),                 mock.patch.object(module, "tofu_binary", return_value="tofu"), redirect_stdout(io.StringIO()):
            self.assertEqual(module.main(["apply", stack, "--commit", "1" * 40]), 0)
        return calls

    def test_every_tofu_command_is_built_with_the_stack_s_variables(self) -> None:
        # One class, three incidents: `state list` (2026-12-02 05:00Z, a Lakekeeper backend key), `show` (#1948) and
        # `apply` (#1956) of an encrypted edge stack each ran once without the variables and failed. Every OpenTofu
        # command line comes from tofu_args, and each call names its variables (None only for the no-backend
        # validation); a command added later is listed here and must be one of these.
        import ast

        tree = ast.parse(SCRIPT.read_text(encoding="utf-8"))
        wrapper = next(node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == "tofu")
        built = {}
        for node in ast.walk(tree):
            if not isinstance(node, ast.Call) or not isinstance(node.func, ast.Name):
                continue
            if wrapper.lineno <= node.lineno <= wrapper.end_lineno:
                continue  # tofu() hands its own caller's command and variables to tofu_args
            position = {"tofu": 2, "tofu_args": 0}.get(node.func.id)
            if position is None:
                continue
            command = node.args[position]
            self.assertIsInstance(command, ast.Constant, ast.unparse(node))
            inputs = next((keyword.value for keyword in node.keywords if keyword.arg == "inputs"), None)
            self.assertIsNotNone(inputs, f"line {node.lineno}: {ast.unparse(node)} names no variables")
            built.setdefault(command.value, set()).add(ast.unparse(inputs))
        self.assertEqual(built, {"init": {"inputs", "None"}, "plan": {"inputs"},
                                 "force-unlock": {"inputs"}, "show": {"inputs"}, "apply": {"inputs"},
                                 "output": {"inputs"}, "fmt": {"None"}, "validate": {"None"},
                                 "test": {"None"}})
        binary = [node.lineno for node in ast.walk(tree) if isinstance(node, ast.Call)
                  and isinstance(node.func, ast.Name) and node.func.id == "tofu_binary"]
        args_def = next(node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == "tofu_args")
        self.assertTrue(all(args_def.lineno <= line <= args_def.end_lineno for line in binary),
                        f"tofu_binary() outside tofu_args at lines {binary}")
        module = load()
        with mock.patch.object(module, "tofu_binary", return_value="tofu"):
            for command in ("show", "apply", "output", "force-unlock", "plan", "init"):
                self.assertIn("-var-file=v.json", module.tofu_args(command, "x", inputs=pathlib.Path("v.json")))
                with self.assertRaises(ValueError):
                    module.tofu_args(command, "x", inputs=None)
            self.assertEqual(module.tofu_args("init", "-backend=false", inputs=None), ["tofu", "init", "-backend=false"])

    def test_prod_is_snapshotted_before_a_plan_that_is_not_empty_is_applied(self) -> None:
        module = load()
        calls = self.run_apply(module, "lakekeeper-prod")
        self.assertEqual([call[0] for call in calls if call[0] in ("snapshot", "apply")], ["snapshot", "apply"])
        self.assertNotIn("-destroy", next(call for call in calls if call[:2] == ("tofu", "plan")))

    def test_only_a_change_to_the_instance_or_work_on_it_is_snapshotted(self) -> None:
        # W133, 2026-12-09: every release replaces the reconciler's and the acceptance task's definitions (they run the
        # release's image), so a snapshot before any plan that is not empty was one per
        # release: 100 in a week, RDS's quota. The migrations, the bootstrap and the instance itself are what it is for.
        module = load()
        stack = module.contract()["ci"]["stacks"]["lakekeeper-prod"]
        release = [{"address": address, "actions": ["delete", "create"]} for address in
                   ("aws_ecs_task_definition.reconciler", "terraform_data.reconcile", "aws_ecs_task_definition.acceptance")]
        self.assertEqual(module.database_work(stack, release), [])
        migration = [*release, {"address": "terraform_data.catalog_migrate", "actions": ["delete", "create"]},
                     {"address": "aws_db_instance.catalog", "actions": ["update"]}]
        self.assertEqual(module.database_work(stack, migration), ["aws_db_instance.catalog", "terraform_data.catalog_migrate"])
        # And the apply hands the snapshot step exactly that.
        calls = self.run_apply(module, "lakekeeper-prod", [change["address"] for change in release])
        self.assertIn(("snapshot", []), calls)
        calls = self.run_apply(module, "lakekeeper-prod", ["terraform_data.reconcile", "terraform_data.catalog_migrate"])
        self.assertIn(("snapshot", ["terraform_data.catalog_migrate"]), calls)

    def test_the_database_work_is_what_the_database_admits(self) -> None:
        # Derived from the stack, never a list to keep by hand: the instance, and each one-off task (a terraform_data
        # that runs a task definition) whose security group the database's ingress admits. The reconciler reaches the
        # catalog's API, not the database, and is not one.
        module = load()
        stack = module.contract()["ci"]["stacks"]["lakekeeper-prod"]
        text = "\n".join(path.read_text(encoding="utf-8") for path in (module.PLATFORM / stack["dir"]).glob("*.tf"))
        blocks = {f"{kind}.{name}": body for kind, name, body in
                  re.findall(r'^resource "([a-z_]+)" "([a-z_]+)" \{\n(.*?)^\}', text, re.MULTILINE | re.DOTALL)}
        ingress = blocks["aws_vpc_security_group_ingress_rule.database"]
        admitted = set(re.findall(r"= aws_security_group\.([a-z_]+)\.id", ingress.split("security_group_id")[0]))
        self.assertTrue(admitted)
        one_offs = {address for address, body in blocks.items() if address.startswith("terraform_data.")
                    and "TASK_DEFINITION" in body
                    and re.search(r"SECURITY_GROUP\s*=\s*aws_security_group\.([a-z_]+)(?:\[\d+\])?\.id", body).group(1) in admitted}
        instances = {address for address in blocks if address.startswith("aws_db_instance.")}
        self.assertEqual(sorted(stack["snapshot_before_apply"]["database_work"]), sorted(one_offs | instances))
        self.assertNotIn("terraform_data.reconcile", stack["snapshot_before_apply"]["database_work"])

    def test_only_the_snapshots_this_step_made_beyond_the_newest_or_past_the_retention_go(self) -> None:
        module = load()
        now = module.datetime.datetime(2099, 1, 10, tzinfo=module.datetime.timezone.utc)
        made = module.snapshot_name("cat", "a" * 40, now)
        self.assertEqual(made, "cat-pre-apply-aaaaaaaaaaaa-209901100000")

        def own(day: int, status: str = "available") -> dict:
            return {"DBSnapshotIdentifier": f"cat-pre-apply-c-2099010{day}0000", "SnapshotCreateTime": f"2099-01-0{day}T00:00:00+00:00", "Status": status}

        others = [{"DBSnapshotIdentifier": "cat-by-hand", "SnapshotCreateTime": "2099-01-01T00:00:00+00:00", "Status": "available"},
                  {"DBSnapshotIdentifier": "cat-final", "SnapshotCreateTime": "2099-01-01T00:00:00+00:00", "Status": "available"}]
        snapshots = [own(1), *[own(day) for day in range(4, 10)], *others]
        # Past the retention (the 1st), and beyond the newest three of the rest (the 4th to 6th); never another's.
        self.assertEqual(module.expired(snapshots, "cat", now, 7, 3),
                         ["cat-pre-apply-c-209901010000", "cat-pre-apply-c-209901040000", "cat-pre-apply-c-209901050000",
                          "cat-pre-apply-c-209901060000"])
        # One being deleted is going and is not counted; one still being made is counted and never deleted.
        self.assertEqual(module.expired([own(9, "deleting"), own(8), own(7, "creating"), own(6)], "cat", now, 7, 1),
                         ["cat-pre-apply-c-209901060000"])

    def test_a_full_quota_is_freed_before_the_snapshot_and_the_count_stays_bounded(self) -> None:
        # W133, 2026-12-09: 100 of this step's snapshots, and its create refused (SnapshotQuotaExceeded) before its
        # delete could run, so every later apply failed the same way. The delete comes first, down to keep - 1.
        module = load()
        stack = module.contract()["ci"]["stacks"]["lakekeeper-prod"]
        keep = stack["snapshot_before_apply"]["keep"]
        instance = module.lakekeeper_environment(stack)["databases"]["instance"]["identifier"]
        now = module.datetime.datetime.now(module.datetime.timezone.utc)
        listed = [{"DBSnapshotIdentifier": f"{instance}-pre-apply-{index:012d}-x", "Status": "available",
                   "SnapshotCreateTime": (now - module.datetime.timedelta(minutes=index)).isoformat()} for index in range(100)]
        listed.append({"DBSnapshotIdentifier": f"{instance}-final", "Status": "available", "SnapshotCreateTime": now.isoformat()})
        calls = []

        def aws(*args: str) -> str:
            calls.append(args[:3] if args[1] == "wait" else args[:2])
            return json.dumps(listed) if args[:2] == ("rds", "describe-db-snapshots") else ""

        with mock.patch.object(module, "aws", side_effect=aws), redirect_stdout(io.StringIO()):
            module.snapshot(module.contract(), stack, "a" * 40, ["terraform_data.catalog_migrate"])
        order = [call[1] if call[1] != "wait" else "wait" for call in calls]
        self.assertEqual(order.index("create-db-snapshot"), len(order) - 2, "the snapshot is made after every delete")
        self.assertEqual(calls[order.index("create-db-snapshot") - 1], ("rds", "wait", "db-instance-available"))
        self.assertEqual(order.count("delete-db-snapshot"), 100 - (keep - 1))
        self.assertLess(max(index for index, step in enumerate(order) if step == "delete-db-snapshot"), order.index("create-db-snapshot"))

        calls.clear()
        with mock.patch.object(module, "aws", side_effect=aws), redirect_stdout(io.StringIO()):
            module.snapshot(module.contract(), stack, "a" * 40, [])
        self.assertNotIn(("rds", "create-db-snapshot"), calls, "no work on the database, no snapshot")
        self.assertEqual(sum(call == ("rds", "delete-db-snapshot") for call in calls), 100 - keep)

    def test_only_a_stack_with_its_own_database_instance_is_snapshotted(self) -> None:
        module = load()
        for name, stack in module.contract()["ci"]["stacks"].items():
            if stack.get("snapshot_before_apply"):
                self.assertIsNotNone(module.lakekeeper_environment(stack)["databases"]["instance"], name)
                self.assertGreater(stack["snapshot_before_apply"]["retention_days"], 0)
                # Far below RDS's 100 manual snapshots a region, which other snapshots share.
                self.assertTrue(1 <= stack["snapshot_before_apply"]["keep"] <= 10, name)


# What OpenTofu prints when a state's lock is held (a value-free copy of the 2026-11-23 front-door message).
EDGE_LOCK = ("Error: Error acquiring the state lock\n\nError message: operation error S3: PutObject, StatusCode: 412\n"
             "Lock Info:\n  ID:        1021d4b4-e9d3-8ad0-e1c2-e2eb3576801a\n"
             "  Path:      foundation-platform-edge-settings-state-prod/cdn/terraform.tfstate\n"
             "  Operation: OperationTypeApply\n  Who:       {who}\n  Version:   1.13.10\n")
EDGE_SECRETS = {"CLOUDFLARE_API_TOKEN": "edge-token-value", "CLOUDFLARE_ACCOUNT_ID": "0123456789abcdef",
                "PERFECTORY_CI_TOFU_STATE_TOKEN_ID": "state-token-id", "PERFECTORY_CI_TOFU_STATE_TOKEN": "state-token-value"}
IN_THE_WORKFLOW = {"GITHUB_ACTIONS": "true", "GITHUB_REPOSITORY": "o/r", "GITHUB_RUN_ID": "77",
                   "GITHUB_WORKFLOW_REF": "o/r/.github/workflows/cloudflare-apply.yml@refs/heads/main"}


class TheEdgeStacks(unittest.TestCase):
    """the edge stacks run through the same script in the cloudflare-apply workflow, their state in R2
    with the bucket's key pair in a backend file, and W119's lock, memory and loud-failure rules."""

    def setUp(self) -> None:
        self.module = load()
        self.contract = self.module.contract()
        self.work = pathlib.Path(tempfile.mkdtemp(prefix="aws-stack-edge-"))
        self.addCleanup(shutil.rmtree, self.work, True)

    def test_the_edge_stacks_are_the_contract_s_apart_from_the_aws_stacks_and_ci_applies_them(self) -> None:
        every = self.module.stacks(self.contract)
        edge = self.contract["ci"]["cloudflare"]["stacks"]
        self.assertEqual(set(edge), {"identity-edge", "shape-ledger", "lakehouse-bucket", "cdn"})
        self.assertFalse(set(edge) & set(self.contract["ci"]["stacks"]), "a pull request plans ci.stacks with the plan role")
        for name in edge:
            self.assertTrue(every[name]["edge"])
            self.assertEqual(every[name]["applied_by"], "ci")
            self.assertTrue((ROOT / "platforms" / "foundation-platform" / every[name]["dir"] / "main.tf").is_file())

    def test_an_edge_stack_s_variables_come_from_the_secrets_and_the_contract_and_are_masked(self) -> None:
        out = io.StringIO()
        with mock.patch.dict(os.environ, {**EDGE_SECRETS, "GITHUB_ACTIONS": "true"}), redirect_stdout(out):
            values = self.module.variables(self.contract, self.module.stacks(self.contract)["shape-ledger"], None)
        self.assertEqual(values, {"account_id": "0123456789abcdef", "state_kms_key_id": "alias/perfectory-edge-state",
                                  "state_kms_region": self.contract["region"]})
        self.assertIn("::add-mask::0123456789abcdef", out.getvalue())

    def test_a_missing_secret_fails_the_run_and_names_it(self) -> None:
        with mock.patch.dict(os.environ, {}, clear=True), self.assertRaises(SystemExit) as raised:
            self.module.variables(self.contract, self.module.stacks(self.contract)["shape-ledger"], None)
        self.assertIn("CLOUDFLARE_ACCOUNT_ID", str(raised.exception))
        self.assertIn("cloudflare-prod", str(raised.exception))

    def test_the_backend_file_holds_the_bucket_s_key_pair_and_only_its_owner_reads_it(self) -> None:
        path = self.work / "backend.hcl"
        out = io.StringIO()
        with mock.patch.dict(os.environ, {**EDGE_SECRETS, "GITHUB_ACTIONS": "true"}), redirect_stdout(out):
            self.module.edge_backend(self.contract, self.module.stacks(self.contract)["cdn"], path)
        secret = hashlib.sha256(b"state-token-value").hexdigest()
        text = path.read_text(encoding="utf-8")
        self.assertIn(f'bucket = "{self.contract["ci"]["cloudflare"]["state_bucket"]}"\nkey = "cdn/terraform.tfstate"\n', text)
        self.assertIn('endpoints = { s3 = "https://0123456789abcdef.r2.cloudflarestorage.com" }', text)
        self.assertIn(f'access_key = "state-token-id"\nsecret_key = "{secret}"\n', text)
        self.assertIn(f"::add-mask::{secret}", out.getvalue(), "the derived secret is masked before anything prints it")
        if os.name == "posix":
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)

    def run_edge(self, arguments: list[str], plans: list[tuple[int, str]], running: str = "77\n") -> tuple[list, str, int]:
        calls = []

        def tofu(_, __, *args, inputs, stdout=None):
            calls.append(tuple(self.module.tofu_args(*args, inputs=inputs)))
            return 0

        def tofu_plan(_, __, ___, command):
            calls.append(tuple(command))
            return plans.pop(0)

        shown = mock.Mock(returncode=0, stdout=json.dumps({"resource_changes": [], "output_changes": {}}))
        out = io.StringIO()
        with mock.patch.object(self.module, "account_is_the_contract_s"), mock.patch.object(self.module, "variables", return_value={}), \
                mock.patch.object(self.module, "tofu", side_effect=tofu), mock.patch.object(self.module, "tofu_plan", side_effect=tofu_plan), \
                mock.patch.object(self.module, "apply", side_effect=lambda *a: calls.append(("apply",)) or 0), \
                mock.patch.object(self.module, "gh", return_value=running), \
                mock.patch.object(self.module.subprocess, "run", return_value=shown), mock.patch.object(self.module, "tofu_binary", return_value="tofu"), \
                mock.patch.object(self.module, "work_root", return_value=self.work), \
                mock.patch.dict(os.environ, {**EDGE_SECRETS, **IN_THE_WORKFLOW}), redirect_stdout(out), redirect_stderr(io.StringIO()):
            status = self.module.main(arguments)
        return calls, out.getvalue(), status

    def test_an_edge_apply_inits_with_the_backend_file_and_removes_it(self) -> None:
        calls, _, status = self.run_edge(["apply", "cdn", "--commit", "1" * 40], [(2, "")])
        self.assertEqual(status, 0)
        backend = self.work / "cdn" / "backend.hcl"
        self.assertIn(f"-backend-config={backend}", calls[0])
        self.assertEqual([call[1] if call[0] == "tofu" else call[0] for call in calls], ["init", "plan", "apply"])
        self.assertFalse(backend.exists(), "the key pair does not outlive the run")
        for call in calls:
            self.assertNotIn("state-token-value", " ".join(call), "a value never reaches a command line")

    def test_a_lock_a_finished_run_of_the_workflow_left_is_released_and_logged(self) -> None:
        calls, out, status = self.run_edge(["apply", "cdn", "--commit", "1" * 40],
                                           [(1, EDGE_LOCK.format(who="runner@fv-az123-456")), (2, "")])
        self.assertEqual(status, 0)
        self.assertEqual([call[1] if call[0] == "tofu" else call[0] for call in calls], ["init", "plan", "force-unlock", "plan", "apply"])
        self.assertTrue(calls[2][2].startswith("-var-file="), calls[2])
        self.assertEqual(calls[2][3:], ("-force", "1021d4b4-e9d3-8ad0-e1c2-e2eb3576801a"))
        self.assertIn("released the state lock 1021d4b4-e9d3-8ad0-e1c2-e2eb3576801a", out)

    def test_a_lock_stays_while_another_run_of_the_workflow_is_in_progress(self) -> None:
        with self.assertRaises(SystemExit):
            self.run_edge(["apply", "cdn", "--commit", "1" * 40], [(1, EDGE_LOCK.format(who="runner@fv-az123-456"))],
                          running="77\n78\n")

    def test_a_lock_someone_else_holds_stays_an_error(self) -> None:
        for holder in ("admin@laptop", "root@d0cec4949e25"):
            with self.subTest(holder=holder), self.assertRaises(SystemExit):
                self.run_edge(["apply", "cdn", "--commit", "1" * 40], [(1, EDGE_LOCK.format(who=holder))])
        with mock.patch.dict(os.environ, {**IN_THE_WORKFLOW, "GITHUB_WORKFLOW_REF": "o/r/.github/workflows/aws-apply.yml@refs/heads/main"}), \
                mock.patch.object(self.module, "gh", side_effect=AssertionError("asked")):
            self.assertIsNone(self.module.stale_lock(EDGE_LOCK.format(who="runner@fv-az123-456")), "only the edge workflow's own runs")
        with mock.patch.dict(os.environ, {"GITHUB_ACTIONS": "false"}):
            self.assertIsNone(self.module.stale_lock(EDGE_LOCK.format(who="runner@fv-az123-456")), "never from a laptop")

    def test_a_killed_plan_is_named_a_likely_memory_kill(self) -> None:
        with self.assertRaises(SystemExit) as raised:
            self.run_edge(["apply", "cdn", "--commit", "1" * 40], [(-9, "")])
        self.assertIn("killed (exit 137, SIGKILL), most likely out of memory", str(raised.exception))
        with self.assertRaises(SystemExit) as raised:
            self.module.killed(137, "tofu apply of cdn")
        self.assertIn("tofu apply of cdn", str(raised.exception))

    def test_the_daily_plan_fails_on_drift_and_says_so(self) -> None:
        errors = io.StringIO()
        with redirect_stderr(errors):
            _, _, status = self.run_edge(["plan", "cdn", "--commit", "1" * 40, "--no-lock", "--require-no-changes"], [(2, "")])
        self.assertEqual(status, 3)
        self.assertNotIn("SSO", errors.getvalue())

    def test_the_front_follows_every_apply_of_the_aws_stacks_that_ran(self) -> None:
        # A red one or the daily one may have moved the services too; one that ran no job (its release failed) has not.
        workflow = aws_stack.yaml_file(ROOT / ".github" / "workflows" / "cloudflare-apply.yml")
        self.assertEqual(workflow["jobs"]["target"]["if"], "${{ github.ref == 'refs/heads/main' && (github.event_name != 'workflow_run' || github.event.workflow_run.conclusion != 'skipped') }}")
        self.assertIn("github.event.workflow_run.conclusion == 'skipped' && '-unbuilt'", workflow["concurrency"]["group"])

    def test_the_workflow_runs_the_script_for_each_edge_stack_and_is_in_the_release_scope(self) -> None:
        workflow = (ROOT / ".github" / "workflows" / "cloudflare-apply.yml").read_text(encoding="utf-8")
        self.assertIn("aws-stack.py target --ref HEAD --workflow .github/workflows/cloudflare-apply.yml", workflow)
        for name in self.contract["ci"]["cloudflare"]["stacks"]:
            self.assertIn(f"aws-stack.py apply {name} ", workflow)
            self.assertIn(f"aws-stack.py plan {name} ", workflow)
        # Each stack's job and the workers job name the role from the contract by
        # scripts/ci/aws-role.py (SSOT item 8) and assume that output.
        jobs = len(self.contract["ci"]["cloudflare"]["stacks"]) + 1
        self.assertEqual(workflow.count("run: python3 scripts/ci/aws-role.py cloudflare"), jobs)
        self.assertEqual(workflow.count("role-to-assume: ${{ steps.aws.outputs.cloudflare }}"), jobs)
        spec = importlib.util.spec_from_file_location("aws_role", ROOT / "scripts" / "ci" / "aws-role.py")
        aws_role = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(aws_role)
        named = dict(line.split("=", 1) for line in aws_role.outputs(self.contract, ["cloudflare"]))
        self.assertTrue(named["cloudflare"].endswith(f"role/perfectory-ci/{self.contract['ci']['cloudflare']['role']}"), named)
        self.assertIn(f"environment: {self.contract['ci']['cloudflare']['environment']}", workflow)
        # The environment's secrets by their names; the edge apply token reaches OpenTofu as CLOUDFLARE_API_TOKEN.
        for name, secret in {"CLOUDFLARE_API_TOKEN": "PERFECTORY_CI_EDGE_APPLY_TOKEN", "CLOUDFLARE_ACCOUNT_ID": "CLOUDFLARE_ACCOUNT_ID",
                             "PERFECTORY_CI_TOFU_STATE_TOKEN_ID": "PERFECTORY_CI_TOFU_STATE_TOKEN_ID",
                             "PERFECTORY_CI_TOFU_STATE_TOKEN": "PERFECTORY_CI_TOFU_STATE_TOKEN"}.items():
            self.assertIn(name, self.module.EDGE_SECRETS)
            # The workers job reads the account id too, with its own token.
            self.assertEqual(workflow.count(f"{name}: ${{{{ secrets.{secret} }}}}"),
                             len(self.contract["ci"]["cloudflare"]["stacks"]) + (name == "CLOUDFLARE_ACCOUNT_ID"))
        self.assertEqual(workflow.count("CLOUDFLARE_API_TOKEN: ${{ secrets.PERFECTORY_CI_WORKERS_DEPLOY_TOKEN }}"), 1)
        # The alarm channel's webhook goes to the one stack that makes the alerts.
        webhook = "PERFECTORY_CI_EDGE_SLACK_WEBHOOK: ${{ secrets.PERFECTORY_CI_EDGE_SLACK_WEBHOOK }}"
        self.assertEqual(workflow.count(webhook), 1)
        self.assertIn(webhook, workflow.split("\n  identity-edge:\n")[1].split("\n  shape-ledger:\n")[0])
        scope = json.loads((ROOT / "tools" / "ci" / "change-scope.json").read_text(encoding="utf-8"))
        self.assertIn(".github/workflows/cloudflare-apply.yml", scope["path_sets"]["foundation"])


class OnlyTheStacksAReleaseChanges(unittest.TestCase):
    """A release's run plans a stack only when what it reads differs from its last apply (contract ci.stack_inputs):
    its files, the contract keys it reads, its variables and the records of the stacks it reads; the daily run plans
    every stack whole."""

    def setUp(self) -> None:
        self.module = load()
        self.contract = self.module.contract()
        self.stacks = {name: stack for name, stack in self.module.stacks(self.contract).items()
                       if name in self.contract["ci"]["stacks"] or stack.get("edge")}

    def test_every_path_a_stack_builds_is_declared_and_every_declaration_is_built(self) -> None:
        dynamic = self.contract["ci"]["stack_inputs"]["dynamic"]
        self.assertLessEqual(set(dynamic), set(self.stacks))
        for name, stack in self.stacks.items():
            self.assertEqual(self.module.stack_reads(self.contract, name, stack)[2], set(), name)
            for written in dynamic.get(name, {}):
                bare = json.loads(json.dumps(self.contract))
                del bare["ci"]["stack_inputs"]["dynamic"][name][written]
                self.assertIn(written, self.module.stack_reads(bare, name, stack)[2], f"{name}: {written} is built")

    def test_the_edge_probe_s_files_are_the_ones_declared(self) -> None:
        text = (ROOT / "platforms" / "foundation-platform" / "infra" / "aws" / "edge-probe.tf").read_text(encoding="utf-8")
        listed = re.findall(r'"([^"$]+)"', re.search(r'toset\(\[("scripts/ops/by-pnu-edge-probe\.py".*?)\]\)', text, re.S).group(1))
        declared = self.contract["ci"]["stack_inputs"]["dynamic"]["platform"]["../../${source.key}"]
        self.assertEqual(sorted(listed), sorted(declared))

    def test_what_a_stack_reads_counts_and_nothing_else(self) -> None:
        stack = self.stacks["shape-ledger"]
        paths, keys, _ = self.module.stack_reads(self.contract, "shape-ledger", stack)
        self.assertIn("platforms/foundation-platform/infra/shape-ledger", paths)
        self.assertNotIn("platforms/foundation-platform/infra/cdn", paths)
        self.assertLessEqual(set(self.contract["ci"]["stack_inputs"]["shared"]), paths)
        self.assertEqual(keys, set(), "it reads no key of the platform contract")
        once = self.module.inputs_digest(self.contract, "shape-ledger", stack, {"a": 1, self.module.SOURCE_VARIABLE: "x"})
        self.assertEqual(once, self.module.inputs_digest(self.contract, "shape-ledger", stack, {"a": 1, self.module.SOURCE_VARIABLE: "y"}),
                         "the release's own commit is not an input")
        self.assertNotEqual(once["variables"], self.module.inputs_digest(self.contract, "shape-ledger", stack, {"a": 2})["variables"])
        self.assertIsNone(self.module.inputs_digest(self.contract, "identity-edge", self.stacks["identity-edge"], {}),
                          "a stack the contract plans always has no digest")

    def test_globs_are_opentofu_s(self) -> None:
        pattern = self.module.images.inputs.glob_pattern("a/**/*.{tf,sh}")
        self.assertTrue(pattern.match("a/main.tf") and pattern.match("a/b/c/x.sh"))
        self.assertFalse(pattern.match("a/b/x.py") or pattern.match("b/main.tf"))
        self.assertTrue(self.module.images.inputs.glob_pattern("p?.json").match("p1.json"))

    def test_the_record_is_kept_only_by_main_s_workflows(self) -> None:
        with mock.patch.dict(os.environ, {}, clear=False), mock.patch.object(self.module.subprocess, "run") as called:
            os.environ.pop(self.module.INPUTS_RECORD_ENV, None)
            self.assertIsNone(self.module.inputs_record(self.contract, "platform", self.stacks["platform"]))
            self.module.inputs_record(self.contract, "platform", self.stacks["platform"], "applying")
        called.assert_not_called()

    def run_apply(self, kept: str | None) -> tuple[str, mock.Mock]:
        work = scratch(self)
        output = work / "github-output"
        output.write_text("", encoding="utf-8")
        digest = {"files": "f", "variables": "v"}
        with mock.patch.object(self.module, "account_is_the_contract_s"), mock.patch.object(self.module, "work_root", return_value=work), \
                mock.patch.object(self.module, "variables", return_value={"a": 1}), \
                mock.patch.object(self.module, "inputs_digest", return_value=digest), \
                mock.patch.object(self.module, "inputs_record", return_value=kept), \
                mock.patch.object(self.module, "tofu", side_effect=RuntimeError("planned")) as tofu, \
                mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(output)}), redirect_stdout(io.StringIO()):
            try:
                self.module.main(["apply", "ci", "--commit", "a" * 40, "--skip-unchanged", "--github-output"])
            except RuntimeError:
                pass
        return output.read_text(encoding="utf-8"), tofu

    def test_a_release_skips_a_stack_whose_inputs_are_its_last_apply_s(self) -> None:
        said, tofu = self.run_apply(json.dumps({"files": "f", "variables": "v"}, sort_keys=True))
        tofu.assert_not_called()
        self.assertEqual(said, "changes=false\nchanged=[]\n")

    def test_a_changed_input_a_half_apply_or_no_record_is_planned(self) -> None:
        for kept in (json.dumps({"files": "g", "variables": "v"}, sort_keys=True), "applying", None):
            self.assertTrue(self.run_apply(kept)[1].called, kept)

    def test_release_runs_skip_and_the_daily_run_is_whole(self) -> None:
        self.assertIn("\n  schedule:\n    - cron: ", (ROOT / ".github" / "workflows" / "aws-apply.yml").read_text(encoding="utf-8"))
        for wf in ("aws-apply.yml", "cloudflare-apply.yml"):
            text = (ROOT / ".github" / "workflows" / wf).read_text(encoding="utf-8")
            self.assertIn("SCOPE: ${{ github.event_name == 'workflow_run' && '--skip-unchanged' || '' }}", text)
            self.assertNotIn("--skip-unchanged\"", text)
            self.assertEqual(aws_stack.yaml_file(ROOT / ".github" / "workflows" / wf)["env"]["INPUTS_RECORD"], "1")



class AResourceMovesWithItsState(unittest.TestCase):
    """A declaration that moved to another stack without its state stops the plan."""

    MOVED = {"mode": "managed", "type": "aws_sns_topic", "name": "alarms", "instances": [{"attributes": {"name": "alarms"}}]}
    ALIKE = {"mode": "managed", "type": "aws_security_group", "name": "database", "instances": [{"attributes": {"name": "catalog-database"}}]}

    def setUp(self) -> None:
        self.module = load()
        self.contract = self.module.contract()

    def elsewhere(self, *creates: tuple[str, dict]) -> list[str]:
        states = {"aws-platform/terraform.tfstate": [self.MOVED], "aws-base/terraform.tfstate": [self.MOVED],
                  "lakekeeper-prod/terraform.tfstate": [self.ALIKE], "aws-platform/inputs.sha256": None}

        def aws(*args):
            if args[1] == "list-objects-v2":
                return json.dumps(list(states))
            pathlib.Path(args[-1]).write_text(json.dumps({"resources": states[args[5]]}), encoding="utf-8")
            return "{}"

        plan = {"resource_changes": [{"address": address, "change": {"actions": ["create"], "after": after}} for address, after in creates]}
        with mock.patch.object(self.module, "aws", side_effect=aws):
            return self.module.held_elsewhere(self.contract, "platform", self.contract["ci"]["stacks"]["platform"], plan)

    def test_what_another_state_holds_is_not_made_again(self) -> None:
        self.assertEqual(self.elsewhere(("aws_sns_topic.alarms", {"name": "alarms"})), ["aws_sns_topic.alarms in aws-base/terraform.tfstate"])

    def test_two_stacks_may_use_one_address_for_two_things(self) -> None:
        self.assertEqual(self.elsewhere(("aws_security_group.database", {"name": "platform-database"}), ("terraform_data.x", {"input": 1})), [])

    def test_every_plan_is_checked_before_anything_is_printed_or_applied(self) -> None:
        source = inspect.getsource(self.module.run)
        self.assertLess(source.index("held_elsewhere("), source.index("render("))



class ABranchDownloadsTheStateOnce(unittest.TestCase):
    """Each tofu command over the S3 backend downloads the state again, and a runner outside AWS pays for the bytes: a
    worker branch's plan is made from one copy, which no ending of the run leaves behind."""

    def setUp(self) -> None:
        self.module, self.work = load(), scratch(self)
        self.override = self.module.PLATFORM / self.module.contract()["ci"]["stacks"]["platform"]["dir"] / "state_copy_override.tf.json"

    def plan(self, code: int) -> tuple[list, list, dict]:
        downloads, commands, seen = [], [], {}

        def aws(*args):
            downloads.append(args)
            pathlib.Path(args[-1]).write_text("{}", encoding="utf-8")
            return "{}"

        def tofu(_, __, *args, inputs, stdout=None):
            seen["backend"] = json.loads(self.override.read_text(encoding="utf-8"))["terraform"]["backend"]["local"]["path"]
            return 0

        shown = mock.Mock(returncode=0, stdout=json.dumps({"resource_changes": [], "output_changes": {}}))
        module = self.module
        with mock.patch.object(module, "account_is_the_contract_s"), mock.patch.object(module, "variables", return_value={}), \
                mock.patch.object(module, "aws", side_effect=aws), mock.patch.object(module, "tofu", side_effect=tofu), \
                mock.patch.object(module, "tofu_plan", side_effect=lambda *a: commands.append(a[3]) or (code, "")), \
                mock.patch.object(module.subprocess, "run", return_value=shown), mock.patch.object(module, "tofu_binary", return_value="tofu"), \
                mock.patch.object(module, "work_root", return_value=self.work), redirect_stdout(io.StringIO()):
            try:
                module.main(["plan", "platform", "--commit", "1" * 40, "--no-lock", "--from-copy"])
            except SystemExit:
                seen["failed"] = True
        return downloads, commands, seen

    def test_one_download_and_the_copy_goes_when_the_plan_ends_or_fails(self) -> None:
        for code, failed in ((0, None), (1, True)):
            downloads, (command,), seen = self.plan(code)
            self.assertEqual([args[1] for args in downloads], ["get-object"])
            self.assertEqual(seen.get("failed"), failed)
            self.assertEqual(pathlib.Path(seen["backend"]), self.work / "platform" / "state" / "terraform.tfstate")
            self.assertLessEqual({"-lock=false", "-refresh=false"}, set(command))
            self.assertFalse(self.override.exists() or (self.work / "platform" / "state").exists())

    def test_only_a_branch_s_plan_leaves_aws_unasked(self) -> None:
        self.assertIn('*(["--from-copy"] if scoped else [])', inspect.getsource(self.module.plan_every_stack))
        for workflow in (ROOT / ".github" / "workflows").glob("*.yml"):
            text = workflow.read_text(encoding="utf-8")
            self.assertFalse("--from-copy" in text or "refresh=false" in text, workflow.name)
        with self.assertRaises(SystemExit):
            self.module.main(["apply", "platform", "--commit", "1" * 40, "--from-copy"])


if __name__ == "__main__":
    unittest.main()

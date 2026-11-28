"""The CI identity of the AWS platform account (root ADR-0627, infra/aws-ci) against the stacks it applies.

infra/aws-ci and the stacks the contract's `ci.stacks` names, as the parser reads them (aws_stack.py):

- each role trusts one subject, built from tools/github/repository-identity.json: the plan role a pull request,
  the apply role main's environment, the one tools/github/environments.json lets only main deploy to;
- the plan role reads and changes nothing, and no call it may make returns a workload's data;
- every type a ci stack declares has its service in the plan role's reads and, for a resource, in the apply
  role's writes, so a new kind of resource cannot reach main before the role can apply it (root ADR-0627 §5:
  the class the 2026-11-24 drift cases named, code needing what its definition does not grant);
- every role a ci stack makes is named within the contract's managed names, the only ones the apply role may
  create or change; the apply role writes only the ci stacks' states, never this stack's, and never the CI
  identity; no stack makes a user or a key;
- the contract lists every variable a ci stack declares without a default (the apply gives each one listed).
"""

from __future__ import annotations

import fnmatch
import json
import pathlib
import re
import unittest

import aws_stack
from aws_stack import body, statements

PLATFORM = aws_stack.PLATFORM
ROOT = aws_stack.ROOT
CI_STACK = PLATFORM / "infra" / "aws-ci"
IDENTITY = json.loads((ROOT / "tools" / "github" / "repository-identity.json").read_text(encoding="utf-8"))
ENVIRONMENTS = json.loads((ROOT / "tools" / "github" / "environments.json").read_text(encoding="utf-8"))

# The IAM service of each provider type family, longest prefix first. A type no prefix covers fails the test
# below: map it here and grant its service to the roles in infra/aws-ci.
SERVICES = {
    "aws_budgets_": "budgets",
    "aws_chatbot_": "chatbot",
    "aws_cloudwatch_event_": "events",
    "aws_cloudwatch_log_": "logs",
    "aws_cloudwatch_metric_alarm": "cloudwatch",
    "aws_cognito_": "cognito-idp",
    "aws_db_": "rds",
    "aws_default_security_group": "ec2",
    "aws_ecs_": "ecs",
    "aws_eip": "ec2",
    "aws_iam_policy_document": None,
    "aws_iam_": "iam",
    "aws_internet_gateway": "ec2",
    "aws_lambda_": "lambda",
    "aws_nat_gateway": "ec2",
    "aws_route_table": "ec2",
    "aws_s3_": "s3",
    "aws_secretsmanager_": "secretsmanager",
    "aws_security_group": "ec2",
    "aws_service_discovery_": "servicediscovery",
    "aws_sns_": "sns",
    "aws_subnet": "ec2",
    "aws_vpc": "ec2",
}
# Calls that return a workload's data or run inside it: no plan action may match one.
DATA_CALLS = [
    "secretsmanager:GetSecretValue", "secretsmanager:BatchGetSecretValue", "logs:GetLogEvents", "logs:FilterLogEvents",
    "logs:StartQuery", "logs:GetQueryResults", "logs:StartLiveTail", "logs:GetLogRecord", "lambda:InvokeFunction",
    "ecs:ExecuteCommand", "s3:GetObject", "ssm:GetParameter", "kms:Decrypt", "ec2:GetPasswordData",
]
READ_VERB = re.compile(r"^[a-z0-9-]+:(Describe|Get|List|View)")


def contract() -> dict:
    return aws_stack.contract()


def ci() -> dict:
    return contract()["ci"]


def ci_stacks() -> dict[str, dict]:
    return {name: stack for name, stack in ci()["stacks"].items() if stack["applied_by"] == "ci"}


def directory(stack: dict) -> pathlib.Path:
    return PLATFORM / stack["dir"]


def lakekeeper(environment: str) -> dict:
    return json.loads((PLATFORM / "config" / f"lakekeeper-{environment}.contract.json").read_text(encoding="utf-8"))


def resolve(text: str, stack_dir: pathlib.Path, environment: str | None = None) -> str:
    """A string expression of a stack with its references filled in from the contracts it reads; `each.*` is a
    wildcard. A reference this does not know fails the test that asked."""
    roots = {"contract": contract(), "platform": contract(), "ci": ci(), "repository": IDENTITY}
    if environment:
        roots["env"] = lakekeeper(environment)
        roots["name"] = lakekeeper(environment)["name"]
    if (stack_dir / "collect.tf").exists():
        roots["project"] = contract()["tags"]["project"]
        roots["chatbot"] = contract()["alarms"]["chatbot"]

    def value(expression: str) -> str:
        expression = expression.strip()
        split = re.fullmatch(r'split\("/", (.+)\)\[(\d)\]', expression)
        if split:
            return value(split.group(1)).split("/")[int(split.group(2))]
        if expression.startswith("each."):
            return "*"
        path = expression.split(".")
        if path[0] != "local":
            raise AssertionError(f"cannot resolve `{expression}` in {stack_dir.name}")
        node = roots.get(path[1])
        if node is None:
            local = aws_stack.stack(stack_dir)["locals"].get(path[1])
            if not isinstance(local, str) or len(path) > 2:
                raise AssertionError(f"cannot resolve `{expression}` in {stack_dir.name}")
            return resolve(local, stack_dir, environment)
        for key in path[2:]:
            node = node[key]
        return str(node)

    return re.sub(r"\$\{([^}]+)\}", lambda match: value(match.group(1)), text)


def subject() -> str:
    owner, name = IDENTITY["owner"], IDENTITY["full_name"].split("/")[1]
    return f"repo:{owner['login']}@{owner['id']}/{name}@{IDENTITY['repository_id']}"


def allowed(document: str) -> list[str]:
    return [action for statement in statements(document, CI_STACK).values() if statement.get("effect", "Allow") == "Allow"
            for action in statement.get("actions", [])]


def service_of(type_: str) -> str | None:
    for prefix in sorted(SERVICES, key=len, reverse=True):
        if type_.startswith(prefix):
            return SERVICES[prefix]
    raise AssertionError(f"{type_}: no IAM service is mapped; map it in SERVICES and grant it in infra/aws-ci")


class EachRoleTrustsOneSubject(unittest.TestCase):
    def trust(self, document: str) -> dict:
        [statement] = statements(document, CI_STACK).values()
        self.assertEqual(statement["actions"], ["sts:AssumeRoleWithWebIdentity"])
        self.assertEqual(statement["principals"], [{"identifiers": ["${aws_iam_openid_connect_provider.github.arn}"], "type": "Federated"}])
        conditions = {resolve(condition["variable"], CI_STACK): (condition["test"], [resolve(v, CI_STACK) for v in condition["values"]])
                      for condition in statement["condition"]}
        self.assertEqual(conditions.pop("token.actions.githubusercontent.com:aud"), ("StringEquals", ["sts.amazonaws.com"]))
        [(variable, (test, values))] = conditions.items()
        self.assertEqual((variable, test), ("token.actions.githubusercontent.com:sub", "StringEquals"))
        return values

    def test_the_subject_is_the_repository_s_immutable_one(self) -> None:
        self.assertEqual(resolve(body("local.subject", CI_STACK), CI_STACK), "repo:perfectory-inc@306911903/perfectory-public@1309434805")
        self.assertEqual(resolve(body("local.subject", CI_STACK), CI_STACK), subject())

    def test_the_plan_role_trusts_a_pull_request_only(self) -> None:
        self.assertEqual(self.trust("data.aws_iam_policy_document.plan_trust"), [f"{subject()}:pull_request"])

    def test_the_apply_role_trusts_main_s_environment_only(self) -> None:
        self.assertEqual(self.trust("data.aws_iam_policy_document.apply_trust"), [f"{subject()}:environment:{ci()['environment']}"])

    def test_only_main_deploys_to_that_environment(self) -> None:
        environment = ENVIRONMENTS[ci()["environment"]]
        settings = environment["settings"]
        self.assertEqual(settings["deployment_branch_policy"], {"protected_branches": False, "custom_branch_policies": True})
        self.assertEqual(environment["branch_policies"], [{"name": "main", "type": "branch"}])
        self.assertFalse(settings["can_admins_bypass"])
        # No reviewer and no wait: the merge queue is the approval (root ADR-0627 §2).
        self.assertEqual((settings["reviewers"], settings["wait_timer"]), ([], 0))

    def test_the_roles_sit_under_the_ci_path_and_their_sessions_are_the_contract_s(self) -> None:
        for role in ("plan", "apply"):
            role_body = body(f"aws_iam_role.{role}", CI_STACK)
            self.assertEqual((role_body["name"], role_body["path"]), (f"${{local.ci.{role}.role}}", "${local.ci.path}"))
            self.assertEqual(role_body["max_session_duration"], f"${{local.ci.{role}.session_minutes * 60}}")
            self.assertLessEqual(ci()[role]["session_minutes"], 720)


class ThePlanRoleOnlyReads(unittest.TestCase):
    def test_every_plan_action_is_a_read(self) -> None:
        self.assertEqual([action for action in allowed("data.aws_iam_policy_document.plan") if not READ_VERB.match(action)], [])

    def test_no_plan_action_returns_a_workload_s_data(self) -> None:
        reads = allowed("data.aws_iam_policy_document.plan")
        state = statements("data.aws_iam_policy_document.plan", CI_STACK)["ReadTheStateObjects"]
        self.assertEqual(state["resources"], ["${local.state_bucket}/*"])
        for call in DATA_CALLS:
            matching = [action for action in reads if fnmatch.fnmatchcase(call, action) and not (call == "s3:GetObject" and action == "s3:GetObject")]
            self.assertEqual(matching, [], f"the plan role may call {call}")


class TheRolesCoverWhatTheStacksDeclare(unittest.TestCase):
    def test_every_type_s_service_is_read_by_the_plan_and_written_by_the_apply(self) -> None:
        reads = {action.split(":")[0] for action in allowed("data.aws_iam_policy_document.plan")}
        writes = {action.split(":")[0] for action in allowed("data.aws_iam_policy_document.apply")}
        for name, stack in ci()["stacks"].items():
            parsed = aws_stack.stack(directory(stack))
            for kind in ("resource", "data", "ephemeral"):
                for type_ in parsed[kind]:
                    if not type_.startswith("aws_"):
                        continue
                    service = service_of(type_)
                    if service is None:
                        continue
                    self.assertIn(service, reads, f"{name}: {kind} {type_} reads {service}, which the plan role does not")
                    if kind == "resource":
                        self.assertIn(service, writes, f"{name}: resource {type_} writes {service}, which the apply role does not")

    def test_every_role_and_policy_of_a_ci_stack_is_within_the_managed_names(self) -> None:
        patterns = [pattern for name in ci()["managed_names"] for pattern in (f"/{name}-*", f"/{name}/*")]
        for name, stack in ci_stacks().items():
            stack_dir = directory(stack)
            for type_ in ("aws_iam_role", "aws_iam_policy"):
                for address, block in aws_stack.stack(stack_dir)["resource"].get(type_, {}).items():
                    path = resolve(block.get("path", "/"), stack_dir, stack.get("environment"))
                    full = path + resolve(block["name"], stack_dir, stack.get("environment"))
                    self.assertTrue(any(fnmatch.fnmatchcase(full, pattern) for pattern in patterns),
                                    f"{name}: {type_}.{address} is {full}, outside {patterns}")

    def test_the_apply_role_writes_the_ci_stacks_states_and_not_its_own(self) -> None:
        keys = [contract()["state"]["key"] if "environment" not in stack else lakekeeper(stack["environment"])["state_key"]
                for stack in ci_stacks().values()]
        written = statements("data.aws_iam_policy_document.apply", CI_STACK)["WriteTheStatesCiApplies"]
        self.assertEqual(written["actions"], ["s3:PutObject", "s3:DeleteObject"])
        self.assertEqual(written["resources"], '${[for key in local.ci_state_keys : "${local.state_bucket}/${dirname(key)}/*"]}')
        self.assertIn("local.ci_stacks", body("local.ci_state_keys", CI_STACK))
        self.assertNotIn(ci()["state_key"].split("/")[0], [key.split("/")[0] for key in keys])
        self.assertEqual(len({key.split("/")[0] for key in keys}), len(keys), "two ci stacks share a state directory")

    def test_the_apply_role_never_touches_the_ci_identity_or_lifts_a_boundary(self) -> None:
        apply = statements("data.aws_iam_policy_document.apply", CI_STACK)
        never = apply["NeverTheCiIdentity"]
        self.assertEqual((never["effect"], never["not_actions"], never["resources"]), ("Deny", ["iam:Get*", "iam:List*"], "${local.ci_identity}"))
        self.assertIn("iam:DeleteRolePermissionsBoundary", apply["NeverLiftABoundaryOrMakeAUserOrAKey"]["actions"])
        made = apply["MakeRolesOnlyUnderTheBoundary"]
        self.assertEqual(made["condition"], [{"test": "StringEquals", "values": ["${aws_iam_policy.workload_boundary.arn}"], "variable": "iam:PermissionsBoundary"}])
        self.assertIn("iam:CreateRole", made["actions"])
        for sid, statement in apply.items():
            iam = [action for action in statement.get("actions", []) if action.startswith("iam:") and not READ_VERB.match(action)]
            if statement.get("effect", "Allow") == "Allow" and iam:
                self.assertIn(statement["resources"], ("${local.managed_roles}", "${local.managed_policies}", ["*"]), sid)

    def test_the_boundary_refuses_identity_writes_the_organization_and_the_states(self) -> None:
        boundary = statements("data.aws_iam_policy_document.workload_boundary", CI_STACK)
        writes = boundary["NoIdentityWrites"]["actions"]
        for action in ("iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:UpdateAssumeRolePolicy", "iam:DeleteRolePermissionsBoundary", "iam:CreateAccessKey"):
            self.assertTrue(any(fnmatch.fnmatchcase(action, pattern) for pattern in writes), action)
        self.assertFalse(any(fnmatch.fnmatchcase("iam:PassRole", pattern) for pattern in writes))
        self.assertEqual(boundary["NoState"]["resources"], ["${local.state_bucket}", "${local.state_bucket}/*"])
        self.assertEqual(boundary["NoOrganizationOrAccount"]["actions"], ["account:*", "organizations:*"])

    def test_no_aws_stack_makes_a_user_or_a_key(self) -> None:
        for name, stack in ci()["stacks"].items():
            types = set(aws_stack.stack(directory(stack))["resource"])
            self.assertEqual({t for t in types if t.startswith(("aws_iam_user", "aws_iam_access_key", "aws_iam_group"))}, set(), name)


class TheApplyGivesEveryVariable(unittest.TestCase):
    def test_the_contract_lists_every_variable_without_a_default_and_only_declared_ones(self) -> None:
        for name, stack in ci()["stacks"].items():
            declared = aws_stack.stack(directory(stack))["variable"]
            required = {variable for variable, block in declared.items() if "default" not in block}
            self.assertLessEqual(required, set(stack["variables"]), f"{name}: the apply would not give {sorted(required - set(stack['variables']))}")
            self.assertLessEqual(set(stack["variables"]), set(declared), f"{name}: the stack declares no {sorted(set(stack['variables']) - set(declared))}")

    def test_after_names_a_ci_stack_that_comes_earlier(self) -> None:
        order = list(ci_stacks())
        for name, stack in ci_stacks().items():
            if "after" in stack:
                self.assertLess(order.index(stack["after"]), order.index(name), name)


if __name__ == "__main__":
    unittest.main()

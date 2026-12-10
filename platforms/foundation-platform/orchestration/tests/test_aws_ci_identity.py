"""The CI identity of the AWS platform account (root ADR-0627, infra/aws-ci and its fixed layer infra/aws-ci-root,
root ADR-0640) against the stacks it applies.

infra/aws-ci, infra/aws-ci-root and the stacks the contract's `ci.stacks` names, as the parser reads them (aws_stack.py):

- the fixed layer (root ADR-0640): every CI role and the IAM pipeline role carry the ceiling, which refuses every
  change to the fixed layer, a role without one of the two boundaries, IAM outside the CI's names and the managed
  names, a user, a key, a trust change, the organization and the state bucket's settings; the IAM pipeline role
  writes only the CI's roles (each with the ceiling) and policies and infra/aws-ci's state, and infra/aws-ci makes
  nothing but IAM roles and policies, so it applies all of it and no merged change of infra/aws-ci reaches past the
  ceiling;
- each role trusts its subjects, built from tools/github/repository-identity.json: the plan role a pull request
  (and the IAM pipeline's environment, for its self-check), the apply role main's environment, the IAM pipeline role
  its own environment, each one tools/github/environments.json lets only main deploy to;
- the plan role reads and changes nothing, and no call it may make returns a workload's data but the two a refresh
  needs, each a value its state holds too: the state objects and the stacks' SSM parameters, under the managed
  names (root ADR-0627's 2026-12-04 note);
- the SSM calls are the parameters' reads and writes alone (no shell: SendCommand, StartSession), and the keys
  the apply role makes carry the project's tag, are kept only while they do and are used only by their own
  policy: no IAM statement grants a key's cryptography; this stack's own key is never the apply role's;
- every type a ci stack declares has its service in the plan role's reads and, for a resource, in the apply
  role's writes, so a new kind of resource cannot reach main before the role can apply it (root ADR-0627 §5:
  the class the 2026-11-24 drift cases named, code needing what its definition does not grant);
- every role a ci stack makes is named within the contract's managed names, the only ones the apply role may
  create or change, carries the workload boundary, and is assumed only by an AWS service (a trust that lets an
  account or a person in shows in review as this test failing); the apply role writes only the ci stacks'
  states, never this stack's, never the state bucket's settings and never the CI identity; neither it nor a
  bounded role may open a resource to another principal; no stack makes a user or a key;
- the contract lists every variable a ci stack declares without a default (the apply gives each one listed);
- the workflows assume the contract's roles: the plan role in aws-plan.yml's plan job on a pull request, the apply
  role in aws-apply.yml's jobs, one per stack CI applies (and one that plans the CI identity), each in the
  contract's environment, its own concurrency group, and a timeout below the apply role's session;
- the Lakekeeper canary (root ADR-0633): its job plans prod with the apply role, and only when prod changes reads its
  one secret with the canary role, which main's environment alone may assume and which reads that slot and nothing
  else, while the slot lets no one else read it; prod applies after the canary.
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
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
IDENTITY = json.loads((ROOT / "tools" / "github" / "repository-identity.json").read_text(encoding="utf-8"))
ENVIRONMENTS = json.loads((ROOT / "tools" / "github" / "environments.json").read_text(encoding="utf-8"))

# The IAM service of each provider type family, longest prefix first. A type no prefix covers fails the test
# below: map it here and grant its service to the roles in infra/aws-ci.
SERVICES = {
    "aws_autoscaling_": "autoscaling",
    "aws_backup_": "backup",
    "aws_budgets_": "budgets",
    "aws_chatbot_": "chatbot",
    "aws_cloudwatch_event_": "events",
    "aws_cloudwatch_log_": "logs",
    "aws_cloudwatch_metric_alarm": "cloudwatch",
    "aws_cognito_": "cognito-idp",
    "aws_db_": "rds",
    "aws_default_security_group": "ec2",
    "aws_ec2_instance_type": "ec2",
    "aws_ecs_": "ecs",
    "aws_eip": "ec2",
    "aws_iam_policy_document": None,
    "aws_iam_": "iam",
    "aws_instance": "ec2",
    "aws_internet_gateway": "ec2",
    "aws_kms_": "kms",
    "aws_lambda_": "lambda",
    "aws_launch_template": "ec2",
    "aws_nat_gateway": "ec2",
    "aws_route_table": "ec2",
    "aws_s3_": "s3",
    "aws_secretsmanager_": "secretsmanager",
    "aws_security_group": "ec2",
    "aws_service_discovery_": "servicediscovery",
    "aws_sfn_": "states",
    "aws_sns_": "sns",
    "aws_ssm_": "ssm",
    "aws_subnet": "ec2",
    "aws_vpc": "ec2",
}
# The services a role of the stacks may be assumed by (each role's assume_role_policy).
TRUSTED_SERVICES = {"backup.amazonaws.com", "chatbot.amazonaws.com", "ec2.amazonaws.com", "ecs-tasks.amazonaws.com", "events.amazonaws.com",
                    "lambda.amazonaws.com", "monitoring.rds.amazonaws.com", "restore-testing.backup.amazonaws.com", "states.amazonaws.com"}
# Calls that return a workload's data or run inside it: no plan action may match one.
DATA_CALLS = [
    "secretsmanager:GetSecretValue", "secretsmanager:BatchGetSecretValue", "logs:GetLogEvents", "logs:FilterLogEvents",
    "logs:StartQuery", "logs:GetQueryResults", "logs:StartLiveTail", "logs:GetLogRecord", "lambda:InvokeFunction",
    "ecs:ExecuteCommand", "s3:GetObject", "ssm:GetParameter", "kms:Decrypt", "ec2:GetPasswordData",
]
# IAM access level Read: a describe, get, list or view, and Access Analyzer's ValidatePolicy, which takes a document and
# reads nothing of the account (scripts/deploy/aws-stack.py invalid, W131).
READ_VERB = re.compile(r"^([a-z0-9-]+:(Describe|Get|List|View)|access-analyzer:ValidatePolicy$)")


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
        # An instance's value of a map local (`local.lane_role_suffix[each.key]`) varies as `each.*` does.
        if expression.startswith("each.") or re.fullmatch(r"local\.\w+\[each\.key\]", expression):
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


def role_documents(role: str) -> list[str]:
    """The policy documents of CI role `role` ("plan", "apply"): the managed policies roles.tf attaches to it. The
    roles hold no inline policy (an inline policy of a role is at most 10,240 characters all told, which the apply
    role's outgrew, 2026-12-04)."""
    for address, block in aws_stack.blocks(CI_STACK):
        if address.startswith("aws_iam_role_policy."):
            assert block["role"] != f"${{local.ci.{role}.role}}", f"{address}: inline on {role}"
    policies = body("local.ci_policies", CI_STACK)
    documents = []
    for attachment in body("local.ci_attachments", CI_STACK).values():
        if attachment["role"] == f"${{local.ci.{role}.role}}":
            [document] = re.fullmatch(r"\$\{(data\.aws_iam_policy_document\.[a-z_]+)\.json\}", policies[attachment["policy"]]["document"]).groups()
            documents.append(document)
    # The plan role reads through the fixed layer's ReadOnlyAccess and floor alone (TheReadsUnderReadOnlyAccess).
    assert documents or role == "plan", f"no policy is attached to {role}"
    return documents


def role_statements(role: str) -> dict[str, dict]:
    """Every statement of the role's policies, by sid (each sid once across them)."""
    found: dict[str, dict] = {}
    for document in role_documents(role):
        for sid, statement in statements(document, CI_STACK).items():
            assert sid not in found, f"{role}: sid {sid} twice"
            found[sid] = statement
    return found


def role_allowed(role: str) -> list[str]:
    return [action for statement in role_statements(role).values() if statement.get("effect", "Allow") == "Allow"
            for action in statement.get("actions", [])]


def service_of(type_: str) -> str | None:
    for prefix in sorted(SERVICES, key=len, reverse=True):
        if type_.startswith(prefix):
            return SERVICES[prefix]
    raise AssertionError(f"{type_}: no IAM service is mapped; map it in SERVICES and grant it in infra/aws-ci")


def ceiling() -> dict[str, dict]:
    """The ceiling's statements, by sid (infra/aws-ci-root boundaries.tf, root ADR-0640)."""
    return statements("data.aws_iam_policy_document.ceiling", ROOT_STACK)


def workload_boundary() -> str:
    return f"arn:aws:iam::{contract()['account']['id']}:policy{ci()['path']}{ci()['boundary']}"


def ceiling_arn() -> str:
    return f"arn:aws:iam::{contract()['account']['id']}:policy{ci()['root']['path']}{ci()['ceiling']}"


def iam_statements() -> dict[str, dict]:
    """The IAM pipeline role's statements, by sid: its one managed policy, attached by the fixed layer."""
    attachments = aws_stack.stack(ROOT_STACK)["resource"]["aws_iam_role_policy_attachment"]
    # The other attachment is the AI node's own policy on its role (TheAiNode).
    # And the reads: ReadOnlyAccess and its floor on the plan and apply roles (TheReadsUnderReadOnlyAccess).
    # And the production checks' guard on their role (TheCheckRole).
    assert set(attachments) == {"iam", "ai_node", "ai_node_guard", "reads", "check_guard"}, set(attachments)
    attachment = attachments["iam"]
    assert (attachment["role"], attachment["policy_arn"]) == ("${aws_iam_role.iam.name}", "${aws_iam_policy.iam.arn}")
    assert body("aws_iam_policy.iam", ROOT_STACK)["policy"] == "${data.aws_iam_policy_document.iam.json}"
    assert "aws_iam_role_policy" not in aws_stack.stack(ROOT_STACK)["resource"], "the fixed layer's roles hold no inline policy"
    return statements("data.aws_iam_policy_document.iam", ROOT_STACK)


def arns(expression: str | list, stack_dir: pathlib.Path) -> list[str]:
    """A resources value (a list of strings, or one local naming a list or a string) with every reference filled in."""
    if isinstance(expression, str):
        local = re.fullmatch(r"\$\{local\.([a-z_]+)\}", expression)
        assert local, expression
        found = aws_stack.stack(stack_dir)["locals"][local.group(1)]
        return arns(found, stack_dir) if isinstance(found, list) else [resolve(found, stack_dir)]
    return [entry for item in expression for entry in (arns(item, stack_dir) if re.fullmatch(r"\$\{local\.[a-z_]+\}", item) else [resolve(item, stack_dir)])]


class TheFixedLayer(unittest.TestCase):
    """Root ADR-0640: what CI can grant itself is the ceiling, which only the SSO profile changes; who may assume a CI
    role is the fixed layer's too, and infra/aws-ci holds only what the roles may do."""

    CI_ROLES = {"plan", "apply", "cloudflare", "alarm", "canary", "audit", "check"}

    def test_every_ci_role_and_the_iam_pipeline_role_carry_the_ceiling(self) -> None:
        made = body("aws_iam_policy.ceiling", ROOT_STACK)
        self.assertEqual((made["name"], made["path"], made["policy"]),
                         ("${local.ci.ceiling}", "${local.ci.root.path}", "${data.aws_iam_policy_document.ceiling.json}"))
        self.assertEqual(resolve(body("local.ceiling", ROOT_STACK), ROOT_STACK), ceiling_arn())
        roles = dict(aws_stack.stack(ROOT_STACK)["resource"]["aws_iam_role"])
        # The AI node's role carries the workload boundary under its own path (TheAiNode).
        self.assertEqual(roles.pop("ai_node")["permissions_boundary"], "${aws_iam_policy.workload_boundary.arn}")
        self.assertEqual(set(roles), self.CI_ROLES | {"iam"})
        for address, role in roles.items():
            self.assertEqual(role.get("permissions_boundary"), "${aws_iam_policy.ceiling.arn}", f"aws_iam_role.{address}")
            self.assertEqual(role["path"], "${local.ci.root.path}" if address == "iam" else "${local.ci.path}", f"aws_iam_role.{address}")

    def test_infra_aws_ci_holds_only_what_the_roles_may_do(self) -> None:
        # So the IAM pipeline role, which writes those policies alone, applies all of it; a role (who may assume it),
        # a key, a secret or anything with a resource policy is the fixed layer's (root ADR-0640 D2, the 2026-12-05 review).
        self.assertLessEqual(set(aws_stack.stack(CI_STACK)["resource"]), {"aws_iam_policy", "aws_iam_role_policy", "aws_iam_role_policy_attachment"})
        names = {f"${{local.ci.{role}.role}}" for role in ("plan", "apply", "audit", "check")} | {f"${{local.{role}.role}}" for role in ("cloudflare", "alarm", "canary")}
        for address, block in aws_stack.blocks(CI_STACK):
            if address.startswith("aws_iam_role_policy."):
                self.assertIn(block["role"], names, address)
            elif address.startswith("aws_iam_role_policy_attachment."):
                # One attachment per entry of local.ci_attachments, held below.
                self.assertEqual((address, block["for_each"], block["role"]), ("aws_iam_role_policy_attachment.ci", "${local.ci_attachments}", "${each.value.role}"))
        for address, attachment in body("local.ci_attachments", CI_STACK).items():
            self.assertIn(attachment["role"], names, address)

    def test_the_ceiling_refuses_every_change_to_the_fixed_layer(self) -> None:
        cap = ceiling()
        account = contract()["account"]["id"]
        # Each kind the fixed layer makes, and the ceiling's statement that holds it (a CI role's own policies are the
        # IAM pipeline's to write: OnlyTheIamPipelineChangesTheCi).
        root = cap["NeverTheRoot"]
        held = root["resources"]
        holders = {"aws_iam_openid_connect_provider": ["${local.oidc_provider}"], "aws_iam_policy": ["${local.root_policies}", "${local.workload_boundary}"],
                   "aws_iam_role": ["${local.root_roles}"], "aws_iam_role_policy_attachment": ["${local.root_roles}"],
                   "aws_kms_key": ["${aws_kms_key.edge_state.arn}", "${aws_kms_key.mail_state.arn}"],
                   "aws_kms_alias": ["${aws_kms_alias.edge_state.arn}", "${aws_kms_alias.mail_state.arn}"],
                   "aws_secretsmanager_secret": ["${aws_secretsmanager_secret.canary_r2.arn}"],
                   "aws_secretsmanager_secret_policy": ["${aws_secretsmanager_secret.canary_r2.arn}"]}
        made = aws_stack.stack(ROOT_STACK)["resource"]
        # The AI node's document is held by the guard every CI role carries (no document is ever written) and its role,
        # policy and attachment by IamWritesOnlyOnTheManagedNames (its path is outside them): TheAiNode.
        holders["aws_ssm_document"] = []
        self.assertEqual(set(made) - set(holders), set(), "a new kind in the fixed layer: hold it in the ceiling")
        for type_, names in holders.items():
            self.assertLessEqual(set(names), set(held), type_)
        self.assertIn("${local.state_bucket}/${dirname(local.ci.root.state_key)}/*", held)
        # The layer's roles and policies sit under its path, but the CI's roles (under the CI's) and the workload
        # boundary, which keeps its old name.
        root_roles = resolve(body("local.root_roles", ROOT_STACK), ROOT_STACK)
        root_policies = resolve(body("local.root_policies", ROOT_STACK), ROOT_STACK)
        self.assertEqual(arns(held[:4], ROOT_STACK), [root_roles, root_policies, workload_boundary(),
                                                      f"arn:aws:iam::{account}:oidc-provider/{ci()['oidc']['issuer']}"])
        for address, block in made["aws_iam_policy"].items():
            if address not in ("workload_boundary", "ai_node"):  # ai_node_guard and check_guard sit under the root path
                self.assertEqual(block["path"], "${local.ci.root.path}", f"aws_iam_policy.{address}")
        themselves = cap["NeverTheCiRolesThemselves"]
        self.assertEqual(themselves["resources"], ["${local.ci_roles}"])
        for call in ("iam:CreateRole", "iam:DeleteRole", "iam:PassRole", "iam:PutRolePermissionsBoundary", "iam:TagRole", "iam:UpdateRole"):
            self.assertIn(call, themselves["actions"])
        self.assertEqual(made["aws_iam_openid_connect_provider"]["github"]["url"], "https://${local.ci.oidc.issuer}")
        self.assertEqual(set(made["aws_kms_key"]), {"edge_state", "mail_state"})
        self.assertEqual(set(made["aws_secretsmanager_secret"]), {"canary_r2"})
        # W130c: the mail stack's user and secret (infra/aws-mail-root, SSO only) are held by name.
        self.assertIn("arn:aws:iam::${local.account}:user/${local.contract.identity.smtp.user_name}", held)
        self.assertIn("arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.identity.smtp.secret}-*", held)
        self.assertEqual(ci()["root"]["state_key"].split("/")[0], "aws-ci-root")
        # It refuses everything but reading (and the uses the layer's things are for: the key's for the edge states, the
        # slot's value for the canary role, whose own policy alone lets it read; a plan reads the state).
        uses = {"kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey*", "secretsmanager:GetSecretValue", "s3:GetObject"}
        self.assertEqual(root["effect"], "Deny")
        self.assertNotIn("actions", root)
        self.assertEqual([action for action in root["not_actions"] if not READ_VERB.match(action) and action not in uses], [])
        # A grant on the CI's names never reaches the fixed layer's.
        ci_roles = resolve(body("local.ci_roles", ROOT_STACK), ROOT_STACK)
        iam_role = resolve(body("local.iam_role", ROOT_STACK), ROOT_STACK)
        self.assertEqual(iam_role, f"arn:aws:iam::{account}:role{ci()['root']['path']}{ci()['iam']['role']}")
        self.assertTrue(fnmatch.fnmatchcase(iam_role, root_roles))
        self.assertFalse(fnmatch.fnmatchcase(iam_role, ci_roles))
        self.assertFalse(ci()["root"]["path"].startswith(ci()["path"]))

    def test_the_smtp_user_sends_only_as_the_sender_and_its_key_lives_in_a_state_no_machine_role_decrypts(self) -> None:
        # W130c: SES's SMTP needs an IAM user's key, which only an SSO apply may make, and whose secret is in the
        # state: the mail stack's state is encrypted with a key no machine role may use (every CI role reads the
        # state bucket's objects).
        mail = PLATFORM / contract()["identity"]["smtp"]["dir"]
        made = aws_stack.stack(mail)
        self.assertEqual(set(made["resource"]["aws_iam_access_key"]), {"smtp"})
        main = (mail / "main.tf").read_text(encoding="utf-8")
        self.assertIn('key_provider "aws_kms" "mail"', main)
        self.assertIn("kms_key_id = local.contract.identity.smtp.state_key_alias", main)
        self.assertEqual(main.count("enforced = true"), 2)
        key = {each["sid"]: each for each in body("data.aws_iam_policy_document.mail_state_key", ROOT_STACK)["statement"]}
        # The account root keeps the key's administration (KMS's lockout prevention); no machine role uses it, and the
        # person applying (OrganizationAccountAccessRole, an SSO role) is no machine role.
        self.assertEqual(key["TheAccountsIamUsesTheKey"]["principals"], [{"type": "AWS", "identifiers": ["arn:aws:iam::${local.account}:root"]}])
        only = key["NoMachineRoleUsesTheKey"]
        self.assertEqual(only["effect"], "Deny")
        self.assertIn("kms:Decrypt", only["actions"])
        self.assertEqual(only["condition"], [{"test": "ArnLike", "variable": "aws:PrincipalArn", "values": "${local.machine_roles}"}])
        account = contract()["account"]["id"]
        machine = [f"arn:aws:iam::{account}:role{ci()['path']}*", f"arn:aws:iam::{account}:role{ci()['root']['path']}*",
                   *[f"arn:aws:iam::{account}:role/{name}{tail}" for name in ci()["managed_names"] for tail in ("-*", "/*")]]
        for person in (f"arn:aws:iam::{account}:role/OrganizationAccountAccessRole",
                       f"arn:aws:iam::{account}:role/aws-reserved/sso.amazonaws.com/ap-northeast-2/AWSReservedSSO_Admin_9999"):
            self.assertFalse(any(fnmatch.fnmatchcase(person, pattern) for pattern in machine), person)
        for role in (f"arn:aws:iam::{account}:role{ci()['path']}{ci()['cloudflare']['role']}", "arn:aws:iam::" + account + ":role/perfectory-platform-identity-config-execution"):
            self.assertTrue(any(fnmatch.fnmatchcase(role, pattern) for pattern in machine), role)
        # The ceiling refuses every CI role a write to the mail state.
        self.assertIn("${local.state_bucket}/${dirname(local.contract.identity.smtp.state_key)}/*", ceiling()["NeverTheRoot"]["resources"])
        policies = {name: block for name, block in made["data"]["aws_iam_policy_document"].items()}
        send = {each["sid"]: each for each in policies["smtp"]["statement"]}["SendAsTheSenderOnly"]
        self.assertEqual((send["actions"], send["resources"]), (["ses:SendRawEmail"], ["${local.smtp_identity}"]))
        self.assertEqual(send["condition"], [{"test": "StringEquals", "variable": "ses:FromAddress", "values": ["${local.smtp.sender_address}"]}])
        reads = {each["sid"]: each for each in policies["smtp_secret"]["statement"]}["OnlyTheIdentityConfigReads"]
        self.assertEqual((reads["effect"], reads["actions"]), ("Deny", ["secretsmanager:GetSecretValue"]))
        self.assertEqual(reads["condition"], [{"test": "ArnLike", "variable": "aws:PrincipalArn", "values": "${local.machine_roles}"},
                                              {"test": "ArnNotEquals", "variable": "aws:PrincipalArn", "values": ["${local.smtp_config_reader}"]}])
        version = made["resource"]["aws_secretsmanager_secret_version"]["smtp"]
        self.assertIn("ses_smtp_password_v4", version["secret_string_wo"])
        self.assertNotIn("secret_string", version)

    def test_only_the_iam_pipeline_changes_the_ci_s_policies_and_state(self) -> None:
        only = ceiling()["OnlyTheIamPipelineChangesTheCi"]
        self.assertEqual(only["resources"], ["${local.ci_roles}", "${local.ci_policies}", "${local.state_bucket}/${dirname(local.ci.state_key)}/*"])
        self.assertEqual(only["condition"], [{"test": "ArnNotEquals", "variable": "aws:PrincipalArn", "values": ["${local.iam_role}"]}])
        for call in ("iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:TagPolicy", "s3:PutObject"):
            self.assertTrue(any(fnmatch.fnmatchcase(call, action) for action in only["actions"]), call)
        self.assertFalse([action for action in only["actions"] if READ_VERB.match(action)], "a plan reads them")

    def test_a_role_changes_only_under_its_boundary_and_iam_changes_only_the_named(self) -> None:
        cap = ceiling()
        ours, others = cap["CiRolesOnlyUnderTheCeiling"], cap["OtherRolesOnlyUnderTheWorkloadBoundary"]
        self.assertEqual((ours["effect"], ours["resources"]), ("Deny", ["${local.ci_roles}"]))
        self.assertEqual((others["effect"], others["not_resources"]), ("Deny", ["${local.ci_roles}"]))
        self.assertLessEqual({"iam:AttachRolePolicy", "iam:PutRolePolicy"}, set(ours["actions"]))
        self.assertLessEqual({"iam:AttachRolePolicy", "iam:CreateRole", "iam:PutRolePolicy", "iam:PutRolePermissionsBoundary"}, set(others["actions"]))
        # StringNotEquals is true on a missing key: a role without a boundary is refused.
        for statement, boundary in ((ours, ceiling_arn()), (others, workload_boundary())):
            [condition] = statement["condition"]
            self.assertEqual((condition["test"], condition["variable"]), ("StringNotEquals", "iam:PermissionsBoundary"))
            self.assertEqual([resolve(value, ROOT_STACK) for value in condition["values"]], [boundary])
        named = cap["IamWritesOnlyOnTheManagedNames"]
        self.assertEqual((named["effect"], named["actions"]), ("Deny", "${local.identity_writes}"))
        names = re.findall(r"local\.([a-z_]+)", named["not_resources"])
        self.assertEqual(names, ["ci_roles", "ci_policies", "service_linked_roles", "managed_iam"])
        account = contract()["account"]["id"]
        self.assertEqual([resolve(body(f"local.{name}", ROOT_STACK), ROOT_STACK) for name in names[:3]],
                         [f"arn:aws:iam::{account}:role{ci()['path']}*", f"arn:aws:iam::{account}:policy{ci()['path']}*",
                          f"arn:aws:iam::{account}:role/aws-service-role/*"])
        # The stacks' managed names, kind by kind in the forms the stacks use, never a user, a group or an identity
        # provider (the 2026-12-05 review: one pattern for every kind let those through under a managed name).
        managed = body("local.managed_iam", ROOT_STACK)
        self.assertIn("local.ci.managed_names", managed)
        forms = re.findall(r'"((?:role|policy|instance-profile)/\$\{name\}[^"]*)"', managed)
        self.assertEqual(forms, ["role/${name}-*", "role/${name}/*", "policy/${name}-*", "instance-profile/${name}-*"])
        patterns = [f"arn:aws:iam::{account}:{form.replace('${name}', name)}" for name in ci()["managed_names"] for form in forms]
        for name, stack in ci_stacks().items():
            for type_, kind in (("aws_iam_role", "role"), ("aws_iam_policy", "policy")):
                for address, block in aws_stack.stack(directory(stack))["resource"].get(type_, {}).items():
                    path = resolve(block.get("path", "/"), directory(stack), stack.get("environment"))
                    made = f"arn:aws:iam::{account}:{kind}{path}{resolve(block['name'], directory(stack), stack.get('environment'))}"
                    self.assertTrue(any(fnmatch.fnmatchcase(made, pattern) for pattern in patterns), f"{name}: {type_}.{address} is {made}")
        for name in ci()["managed_names"]:
            for outside in (f"user/{name}-x", f"group/{name}-x", f"oidc-provider/{name}-x.example", f"saml-provider/{name}-x", f"server-certificate/{name}-x"):
                self.assertFalse(any(fnmatch.fnmatchcase(f"arn:aws:iam::{account}:{outside}", pattern) for pattern in patterns), outside)
        for outside in (f"arn:aws:iam::{account}:role{ci()['root']['path']}{ci()['iam']['role']}", f"arn:aws:iam::{account}:role/OrganizationAccountAccessRole",
                        f"arn:aws:iam::{account}:policy{ci()['root']['path']}{ci()['ceiling']}"):
            self.assertFalse(any(fnmatch.fnmatchcase(outside, pattern) for pattern in patterns), outside)

    def test_the_ceiling_keeps_every_deny_a_ci_role_must_keep(self) -> None:
        # Fixed for every CI role, whatever infra/aws-ci's policies say (the 2026-12-05 review: they were the apply
        # role's own guards, which a merged change could lift once the pipeline applies that stack).
        cap = ceiling()
        for call in ("iam:DeleteRolePermissionsBoundary", "iam:CreateUser", "iam:CreateAccessKey", "iam:CreateLoginProfile"):
            self.assertIn(call, cap["NeverLiftABoundaryOrMakeAUserOrAKey"]["actions"], call)
        self.assertEqual(cap["NeverATrustChangeOrTheOrganization"]["actions"], ["account:*", "iam:UpdateAssumeRolePolicy", "organizations:*"])
        self.assertEqual(cap["NeverTheStateBucketSettings"]["resources"], ["${local.state_bucket}"])
        self.assertEqual(cap["NoSharing"]["actions"], "${local.ci.sharing}")
        # BoolIfExists: false or missing, both refused.
        self.assertEqual(cap["SecretPoliciesBlockPublicAccess"]["condition"],
                         [{"test": "BoolIfExists", "variable": "secretsmanager:BlockPublicPolicy", "values": ["false"]}])
        self.assertEqual(cap["NoKeyPolicyLockoutBypass"]["condition"],
                         [{"test": "Bool", "variable": "kms:BypassPolicyLockoutSafetyCheck", "values": ["true"]}])
        data = cap["NoWorkloadData"]
        self.assertEqual((data["actions"], data["not_resources"]),
                         (["ecs:ExecuteCommand", "secretsmanager:BatchGetSecretValue", "secretsmanager:GetSecretValue"],
                          ["${aws_secretsmanager_secret.canary_r2.arn}",
                           "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.staff.access.client_secret}-*"]))
        for sid, statement in cap.items():
            if sid != "TheRolesOwnPoliciesDecide":
                self.assertEqual(statement["effect"], "Deny", sid)
        # The apply role keeps only what is its own beyond them.
        self.assertEqual(set(statements("data.aws_iam_policy_document.apply_guards", CI_STACK)), {"NeverATrustOrAnAssume"})


class TheIamPipelineRole(unittest.TestCase):
    """Root ADR-0640: the role that applies infra/aws-ci writes the CI roles' policies under the ceiling and that stack's state."""

    def test_it_writes_only_the_ci_roles_policies_and_that_stack_s_state(self) -> None:
        iam = iam_statements()
        state = "${local.state_bucket}/${dirname(local.ci.state_key)}/*"
        for sid, statement in iam.items():
            if statement.get("effect", "Allow") != "Allow":
                continue
            writes = [action for action in statement["actions"] if not READ_VERB.match(action) and action != "s3:ListBucket"]
            if not writes:
                continue
            if all(action.startswith("iam:") for action in writes):
                self.assertIn(statement["resources"], (["${local.ci_roles}"], ["${local.ci_policies}"]), sid)
            elif writes == ["sns:Publish"]:
                # Its job's failure, to the platform's alarm topic only (aws-stack.py notify).
                self.assertEqual(statement["resources"], ["arn:aws:sns:${local.region}:${local.account}:${local.contract.alarms.topic}"], sid)
            else:
                self.assertEqual((sorted(writes), statement["resources"]), (["s3:DeleteObject", "s3:PutObject"], [state]), sid)
        self.assertEqual(resolve(body("local.ci_roles", ROOT_STACK), ROOT_STACK),
                         f"arn:aws:iam::{contract()['account']['id']}:role{ci()['path']}*")

    def test_a_ci_role_s_policies_change_only_with_the_ceiling_on_it_and_no_role_is_made(self) -> None:
        iam = iam_statements()
        changed = iam["ChangeTheCiRolesPoliciesUnderTheCeiling"]
        self.assertEqual(changed["condition"], [{"test": "StringEquals", "variable": "iam:PermissionsBoundary", "values": ["${aws_iam_policy.ceiling.arn}"]}])
        self.assertEqual(set(changed["actions"]), {"iam:AttachRolePolicy", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePolicy"})
        granted = {action for statement in iam.values() if statement.get("effect", "Allow") == "Allow" for action in statement["actions"]}
        for call in ("iam:CreateRole", "iam:DeleteRole", "iam:PutRolePermissionsBoundary", "iam:TagRole", "iam:UpdateRole", "iam:UpdateAssumeRolePolicy"):
            self.assertFalse([action for action in granted if fnmatch.fnmatchcase(call, action)], call)
        attach = iam["AttachOnlyTheCisOwnPolicies"]
        self.assertEqual((attach["effect"], attach["condition"]),
                         ("Deny", [{"test": "ArnNotLike", "variable": "iam:PolicyARN", "values": ["${local.ci_policies}"]}]))

    def test_it_never_touches_the_fixed_layer_hands_a_role_on_or_assumes_one(self) -> None:
        iam = iam_statements()
        self.assertEqual(iam["NeverTheRoot"]["resources"], ceiling()["NeverTheRoot"]["resources"][:4])
        self.assertEqual(iam["NeverTheRoot"]["not_actions"], ["iam:Get*", "iam:List*"])
        self.assertEqual(iam["NeverAHandOverATrustOrAnAssume"]["actions"],
                         ["iam:PassRole", "iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity"])

    def test_it_reads_what_a_plan_of_either_layer_refreshes(self) -> None:
        reads = {action for statement in iam_statements().values() if statement.get("effect", "Allow") == "Allow"
                 for action in statement["actions"]}
        for stack_dir in (CI_STACK, ROOT_STACK):
            parsed = aws_stack.stack(stack_dir)
            for kind in ("resource", "data"):
                for type_ in parsed[kind]:
                    service = service_of(type_)
                    if service is not None:
                        self.assertTrue(any(action.startswith(f"{service}:") and READ_VERB.match(action) for action in reads),
                                        f"{stack_dir.name}: {kind} {type_} reads {service}")
        self.assertLessEqual({"kms:ListAliases", "kms:DescribeKey", "access-analyzer:ValidatePolicy"}, reads)


class EachRoleTrustsOneSubject(unittest.TestCase):
    """Every CI role and its trust are the fixed layer's (infra/aws-ci-root roles.tf, iam.tf)."""

    def trust(self, document: str) -> dict:
        [statement] = statements(document, ROOT_STACK).values()
        self.assertEqual(statement["actions"], ["sts:AssumeRoleWithWebIdentity"])
        self.assertEqual(statement["principals"], [{"identifiers": ["${aws_iam_openid_connect_provider.github.arn}"], "type": "Federated"}])
        conditions = {resolve(condition["variable"], ROOT_STACK): (condition["test"], [resolve(v, ROOT_STACK) for v in condition["values"]])
                      for condition in statement["condition"]}
        self.assertEqual(conditions.pop("token.actions.githubusercontent.com:aud"), ("StringEquals", ["sts.amazonaws.com"]))
        [(variable, (test, values))] = conditions.items()
        self.assertEqual((variable, test), ("token.actions.githubusercontent.com:sub", "StringEquals"))
        return values

    def test_the_subject_is_the_repository_s_immutable_one(self) -> None:
        self.assertEqual(resolve(body("local.subject", ROOT_STACK), ROOT_STACK), "repo:perfectory-inc@306911903/perfectory-public@1309434805")
        self.assertEqual(resolve(body("local.subject", ROOT_STACK), ROOT_STACK), subject())

    def test_the_plan_role_trusts_a_pull_request_and_the_self_check_in_main_s_apply_environment(self) -> None:
        # After an apply of infra/aws-ci, a job of main's apply environment plans every stack as the plan role (root
        # ADR-0640 D4). Never the IAM pipeline's environment: its job runs no third-party provider, and the plans of every
        # stack do (the 2026-12-05 review of the second pull request).
        values = self.trust("data.aws_iam_policy_document.plan_trust")
        self.assertEqual(values, [f"{subject()}:pull_request", f"{subject()}:environment:{ci()['environment']}"])
        self.assertNotIn(f"{subject()}:environment:{ci()['iam']['environment']}", values)

    def test_the_apply_role_trusts_main_s_environment_only(self) -> None:
        self.assertEqual(self.trust("data.aws_iam_policy_document.apply_trust"), [f"{subject()}:environment:{ci()['environment']}"])

    def test_the_iam_pipeline_role_trusts_its_own_environment_only(self) -> None:
        self.assertEqual(self.trust("data.aws_iam_policy_document.iam_trust"), [f"{subject()}:environment:{ci()['iam']['environment']}"])
        self.assertNotEqual(ci()["iam"]["environment"], ci()["environment"], "the apply jobs' token would assume it")
        # No other role trusts the IAM pipeline's environment, so its token reaches that role alone.
        for document in ("plan_trust", "apply_trust"):
            self.assertNotIn(f"{subject()}:environment:{ci()['iam']['environment']}", self.trust(f"data.aws_iam_policy_document.{document}"))

    def test_only_main_deploys_to_those_environments(self) -> None:
        for name in (ci()["environment"], ci()["iam"]["environment"]):
            environment = ENVIRONMENTS[name]
            settings = environment["settings"]
            self.assertEqual(settings["deployment_branch_policy"], {"protected_branches": False, "custom_branch_policies": True}, name)
            self.assertEqual(environment["branch_policies"], [{"name": "main", "type": "branch"}], name)
            self.assertFalse(settings["can_admins_bypass"], name)
            # No reviewer and no wait: the merge queue is the approval (root ADR-0627 §2).
            self.assertEqual((settings["reviewers"], settings["wait_timer"]), ([], 0), name)

    def test_the_roles_sit_under_their_paths_and_their_sessions_are_the_contract_s(self) -> None:
        for role in ("plan", "apply"):
            role_body = body(f"aws_iam_role.{role}", ROOT_STACK)
            self.assertEqual((role_body["name"], role_body["path"]), (f"${{local.ci.{role}.role}}", "${local.ci.path}"))
            self.assertEqual(role_body["max_session_duration"], f"${{local.ci.{role}.session_minutes * 60}}")
            self.assertLessEqual(ci()[role]["session_minutes"], 720)
        iam = body("aws_iam_role.iam", ROOT_STACK)
        self.assertEqual((iam["name"], iam["path"], iam["max_session_duration"]),
                         ("${local.ci.iam.role}", "${local.ci.root.path}", "${local.ci.iam.session_minutes * 60}"))
        self.assertLessEqual(ci()["iam"]["session_minutes"], 60)


class TheReadsUnderReadOnlyAccess(unittest.TestCase):
    """What the plan and apply roles read is the fixed layer's (infra/aws-ci-root reads.tf, coordinator 2026-12-09,
    W133): AWS's ReadOnlyAccess, so a new resource type never breaks every plan for want of a hand-listed read, under a
    floor that refuses a workload's data. The plan role holds nothing of infra/aws-ci."""

    def test_the_plan_and_apply_roles_read_through_read_only_access_and_the_floor(self) -> None:
        self.assertEqual(ci()["read_only"]["policy"], "arn:aws:iam::aws:policy/ReadOnlyAccess")
        self.assertEqual(body("local.read_roles", ROOT_STACK),
                         {"plan": "${aws_iam_role.plan.name}", "apply": "${aws_iam_role.apply.name}"})
        attachment = body("aws_iam_role_policy_attachment.reads", ROOT_STACK)
        for policy in ("local.read_only.policy", "aws_iam_policy.reads.arn"):
            self.assertIn(policy, attachment["for_each"])
        # The floor's policy sits under the fixed layer's path, which the IAM pipeline never detaches.
        self.assertEqual(body("aws_iam_policy.reads", ROOT_STACK)["path"], "${local.ci.root.path}")
        self.assertEqual(role_documents("plan"), [])

    def test_every_call_beyond_read_only_access_is_a_read(self) -> None:
        [beyond] = [s for s in statements("data.aws_iam_policy_document.reads", ROOT_STACK).values()
                    if s.get("effect", "Allow") == "Allow"]
        self.assertEqual(beyond["actions"], "${local.read_only.beyond}")
        self.assertEqual([action for action in ci()["read_only"]["beyond"] if not READ_VERB.match(action)], [])

    def test_the_floor_refuses_every_data_call_but_the_states_and_the_stacks_parameters(self) -> None:
        read_only = ci()["read_only"]
        floor = statements("data.aws_iam_policy_document.reads", ROOT_STACK)
        data = floor["NoWorkloadData"]
        self.assertEqual((data["effect"], data["actions"], data["resources"]), ("Deny", "${local.read_only.data_reads}", ["*"]))
        # The two data calls a refresh makes, each returning what the states hold: the state objects, and an SSM
        # parameter's value, which the provider reads decrypted (6.72.0 internal/service/ssm/parameter.go), under the
        # managed names only. Its decryption is the parameters' key's to grant through SSM, so kms:Decrypt stays
        # out of every statement (root ADR-0627's 2026-12-04 note).
        objects, parameters = floor["OnlyTheStatesObjects"], floor["OnlyTheStacksParameters"]
        self.assertEqual((objects["effect"], objects["actions"], objects["not_resources"]),
                         ("Deny", "${local.read_only.objects}", ["${local.state_bucket}/*"]))
        self.assertEqual((parameters["effect"], parameters["actions"], parameters["not_resources"]),
                         ("Deny", "${local.read_only.parameters}", "${local.managed_parameters}"))
        managed = body("local.managed_parameters", ROOT_STACK)
        self.assertIn("local.ci.managed_names", managed)
        self.assertIn(":parameter/${name}-*", managed)
        refused = set(read_only["data_reads"]) | set(read_only["objects"]) | set(read_only["parameters"])
        # ReadOnlyAccess grants no shell in a task (the ceiling refuses it too), no key's cryptography and no
        # invocation; every other data call is refused.
        self.assertEqual(sorted(set(DATA_CALLS) - refused), ["ecs:ExecuteCommand", "kms:Decrypt", "lambda:InvokeFunction"])
        # The states' current objects only: an earlier version of a state may hold what the current one dropped.
        self.assertEqual(read_only["objects"], ["s3:GetObject", "s3:GetObjectAttributes"])
        self.assertLessEqual({"s3:GetObjectVersion", "s3:GetObjectVersionAttributes", "s3:GetObjectVersionTorrent",
                              "s3:GetObjectTorrent"}, set(read_only["data_reads"]))
        # What the review set aside matches a pattern (else it needs no place) and is refused nowhere.
        self.assertEqual(set(read_only["reviewed_not_data"]) & refused, set())
        self.assertIn("ssm:GetDocument", read_only["reviewed_not_data"], "a plan of the AI node's document reads it")
        self.assertLessEqual({"ssm:GetParameter", "ssm:GetParameters", "ssm:GetParametersByPath",
                              "ssm:GetParameterHistory"}, set(read_only["parameters"]))
        for action in read_only["data_reads"] + read_only["reviewed_not_data"]:
            verb = action.partition(":")[2].lower()
            named = (any(verb.startswith(v.lower()) for v in read_only["data_read_verbs"]) if "*" in verb else
                     any(fnmatch.fnmatchcase(action.lower(), pattern.lower()) for pattern in read_only["data_read_patterns"]))
            self.assertTrue(named, f"{action} is listed but the drift check would never name it")

    def test_no_shell_rides_on_the_reads(self) -> None:
        for shell in ("ssm:SendCommand", "ssm:StartSession", "ssm:StartAutomationExecution", "ecs:ExecuteCommand"):
            self.assertFalse(any(fnmatch.fnmatchcase(shell, beyond) for beyond in ci()["read_only"]["beyond"]), shell)


# Every SSM call either role may make: the parameters' reads and writes. Anything else of the service is a shell
# in an instance or a task (SendCommand, StartSession) or a document that runs one.
SSM_CALLS = {"ssm:AddTagsToResource", "ssm:DeleteParameter", "ssm:DescribeParameters", "ssm:GetParameter",
             "ssm:ListTagsForResource", "ssm:PutParameter", "ssm:RemoveTagsFromResource",
             # The AI node's registration and association (root ADR-0643, TheAiNode): reads, and the apply role's writes.
             "ssm:DescribeActivations", "ssm:DescribeAssociation", "ssm:DescribeDocument",
             # A refresh of that document reads its content and sharing too (the plan role).
             "ssm:DescribeDocumentPermission", "ssm:GetDocument",
             "ssm:CreateActivation", "ssm:DeleteActivation", "ssm:CreateAssociation", "ssm:DeleteAssociation",
             "ssm:UpdateAssociation"}
# A key's cryptography: who may do these is the key's own policy, never the CI roles' IAM.
KEY_CRYPTOGRAPHY = ["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey", "kms:GenerateDataKeyWithoutPlaintext",
                    "kms:ReEncryptFrom", "kms:ReEncryptTo", "kms:CreateGrant"]
# What a signing key's one role may do with it (sigstore pkg/signature/kms/aws v1.10.8 client.go, root ADR-0642).
SIGNING = {"kms:DescribeKey", "kms:GetPublicKey", "kms:Sign"}


# The services the apply role holds whole (`<service>:*`), each in the account's Region only: the stacks own every
# resource of theirs there. Any other grant names its actions: the W128 L3 review (2026-12-04) found autoscaling:* and
# RunInstances/TerminateInstances on '*' in the NAT instance's statement, which let an apply stop any instance.
WHOLE_SERVICES = {"chatbot", "cognito-idp", "ecs", "events", "lambda", "rds", "secretsmanager", "servicediscovery", "sns"}


class TheNatInstanceIsHeldToTheProject(unittest.TestCase):
    def test_no_other_service_is_granted_whole(self) -> None:
        whole = {action.split(":")[0] for action in role_allowed("apply") if re.fullmatch(r"[a-z0-9-]+:\*", action)}
        self.assertLessEqual(whole, WHOLE_SERVICES)
        for statement in role_statements("apply").values():
            if statement.get("effect", "Allow") == "Allow" and any(action.split(":")[0] in WHOLE_SERVICES and action.endswith(":*")
                                                                    for action in statement.get("actions", [])):
                # Each in one Region: the account's, or the alarm channel's control Region for chatbot.
                regions = [condition for condition in statement["condition"] if condition["variable"] == "aws:RequestedRegion"]
                self.assertEqual([condition["test"] for condition in regions], ["StringEquals"], statement.get("sid"))

    def test_no_instance_is_stopped_or_terminated_and_every_launch_is_from_the_project_s_template(self) -> None:
        apply = role_statements("apply")
        for sid, statement in apply.items():
            if statement.get("effect", "Allow") != "Allow":
                continue
            for call in ("ec2:TerminateInstances", "ec2:StopInstances", "ec2:RebootInstances", "ec2:ModifyInstanceAttribute"):
                self.assertEqual([action for action in statement.get("actions", []) if fnmatch.fnmatchcase(call, action)], [], sid)
            if any(fnmatch.fnmatchcase("ec2:RunInstances", action) for action in statement.get("actions", [])):
                variables = {condition["variable"] for condition in statement.get("condition", [])}
                self.assertTrue(variables & {"ec2:LaunchTemplate", "aws:ResourceTag/project"}, sid)
        self.assertEqual(apply["LaunchOnlyFromTheProjectsTemplates"]["resources"], ["arn:aws:ec2:${local.region}:${local.account}:launch-template/*"])
        self.assertEqual(apply["KeepTheNatGroup"]["resources"], "${local.managed_autoscaling_groups}")
        self.assertIn("local.ci.managed_names", body("local.managed_autoscaling_groups", CI_STACK))

    def test_an_ec2_tag_is_set_only_as_a_resource_is_made_or_on_the_project_s_own(self) -> None:
        for sid, statement in role_statements("apply").items():
            if statement.get("effect", "Allow") != "Allow":
                continue
            if any(fnmatch.fnmatchcase(call, action) for action in statement.get("actions", []) for call in ("ec2:CreateTags", "ec2:DeleteTags")):
                self.assertIn(statement.get("condition"), (
                    [{"test": "Null", "variable": "ec2:CreateAction", "values": ["false"]}],
                    [{"test": "StringEquals", "variable": "aws:ResourceTag/project", "values": ["${local.contract.tags.project}"]}],
                ), sid)


class TheAiNode(unittest.TestCase):
    """Root ADR-0643: the AI node's role and its one document are the fixed layer's; CI may only register the node and
    associate that document with a commit of main, never run a command or open a session on it."""

    def test_the_role_is_the_hybrid_service_role_outside_every_name_ci_may_write(self) -> None:
        node = ci()["ai_node"]
        role = body("aws_iam_role.ai_node", ROOT_STACK)
        self.assertEqual((role["name"], role["path"]), ("${local.ai_node.role}", "${local.ai_node.path}"))
        for taken in (ci()["path"], ci()["root"]["path"]):
            self.assertFalse(node["path"].startswith(taken), taken)
        for name in ci()["managed_names"]:
            self.assertFalse(node["role"].startswith(f"{name}-"), name)
            self.assertNotEqual(node["path"].strip("/"), name)
        [statement] = statements("data.aws_iam_policy_document.ai_node_trust", ROOT_STACK).values()
        self.assertEqual(statement["principals"], [{"identifiers": ["ssm.amazonaws.com"], "type": "Service"}])
        conditions = {condition["variable"]: (condition["test"], condition["values"]) for condition in statement["condition"]}
        self.assertEqual(conditions, {"aws:SourceAccount": ("StringEquals", ["${local.account}"]),
                                      "aws:SourceArn": ("ArnEquals", ["arn:aws:ssm:${local.region}:${local.account}:*"])})

    def test_the_node_reads_only_its_own_parameters_and_writes_nothing_of_iam(self) -> None:
        granted = statements("data.aws_iam_policy_document.ai_node", ROOT_STACK)
        for sid, statement in granted.items():
            for action in statement["actions"]:
                self.assertFalse(action.startswith(("iam:", "sts:", "kms:")), f"{sid}: {action}")
                if action.startswith("ssm:") and "Parameter" in action and statement.get("effect", "Allow") == "Allow":
                    self.assertNotEqual(statement["resources"], ["*"], f"{sid}: {action} on every parameter")
        self.assertEqual(granted["WriteTheGatewayKeys"]["resources"], ["${local.ai_node_params}/keys/*"])
        # It writes the keys and never reads one back.
        never = granted["NeverReadTheGatewayKeys"]
        self.assertEqual((never["effect"], never["resources"]), ("Deny", ["${local.ai_node_params}/keys", "${local.ai_node_params}/keys/*"]))
        self.assertIn("ssm:GetParametersByPath", never["actions"])
        # A by-path read is checked against the path asked for, so a recursive one of its own path would return the
        # keys past that deny: the node reads by name only, and never by path.
        self.assertEqual(granted["ReadItsOwnParameters"]["actions"], ["ssm:GetParameter", "ssm:GetParameters"])
        self.assertEqual(granted["ReadItsOwnParameters"]["resources"], ["${local.ai_node_params}/*"])
        self.assertEqual((granted["NoParametersByPath"]["effect"], granted["NoParametersByPath"]["actions"],
                          granted["NoParametersByPath"]["resources"]), ("Deny", ["ssm:GetParametersByPath"], ["*"]))
        self.assertEqual(granted["PutTheAgentsMetrics"]["condition"],
                         [{"test": "StringEquals", "variable": "cloudwatch:namespace", "values": ["CWAgent"]}])

    def test_whoever_asks_nothing_reaches_the_node_but_an_association_of_its_document(self) -> None:
        # Root ADR-0643, 2026-12-09 addendum: closed on the node's side, so it holds for every principal of the account
        # (a stack's role, a Lambda's, a user, an administrator), not for a list of them. Run Command, sessions, an
        # automation's runCommand step and a maintenance window's task reach the agent only over the message channels;
        # the agent fetches an association's document with the node's own credentials.
        granted = statements("data.aws_iam_policy_document.ai_node", ROOT_STACK)
        allowed = [action for statement in granted.values() if statement.get("effect", "Allow") == "Allow"
                   for action in statement["actions"]]
        for channel in ("ec2messages", "ssmmessages"):
            self.assertEqual([action for action in allowed if fnmatch.fnmatchcase(channel, action.split(":")[0])], [], channel)
        channel = granted["NoMessageChannel"]
        self.assertEqual((channel["effect"], channel["actions"], channel["resources"]),
                         ("Deny", ["ec2messages:*", "ssmmessages:*"], ["*"]))
        other = granted["NoOtherDocument"]
        self.assertEqual((other["effect"], other["actions"], other["not_resources"]),
                         ("Deny", ["ssm:GetDocument"], ["${local.ai_node_document}"]))
        for sid, statement in granted.items():
            if statement.get("effect", "Allow") == "Allow" and any(fnmatch.fnmatchcase("ssm:GetDocument", action) for action in statement["actions"]):
                self.assertEqual(statement["resources"], ["${local.ai_node_document}"], sid)
        # The association path stands without the channels: list, fetch, report, heartbeat.
        self.assertLessEqual({"ssm:ListInstanceAssociations", "ssm:GetDocument", "ssm:UpdateInstanceAssociationStatus",
                              "ssm:UpdateInstanceInformation"}, set(allowed))

    def test_the_document_runs_only_a_commit_of_main(self) -> None:
        document = body("aws_ssm_document.ai_node_converge", ROOT_STACK)
        self.assertEqual((document["name"], document["document_type"]), ("${local.ai_node.document}", "Command"))
        script = (ROOT_STACK / "ai-node-converge.sh.tftpl").read_text(encoding="utf-8")
        self.assertIn("allowedPattern", str(document["content"]))
        self.assertIn("^[0-9a-f]{40}$", str(document["content"]))
        self.assertIn("commit='{{ commit }}'", script)
        self.assertIn("'+refs/heads/main:refs/remotes/origin/main'", script)
        self.assertIn('merge-base --is-ancestor "$commit" refs/remotes/origin/main', script)
        # The one way out of the check is exit 1, before any checkout.
        self.assertLess(script.index("merge-base --is-ancestor"), script.index("checkout -q --force"))
        # Only the template's three names are filled in; the script's own variables are never ${...}.
        self.assertEqual(set(re.findall(r"\$\{(\w+)\}", script)), {"repository", "sparse", "playbook"})

    def test_every_ci_role_carries_the_guard_and_none_can_take_it_off(self) -> None:
        # Not in the ceiling (a boundary is one policy of 6,144 characters, and it is nearly full): this layer attaches
        # the guard to every CI role, and the IAM pipeline role, which changes their attachments, never detaches it.
        guard = body("aws_iam_policy.ai_node_guard", ROOT_STACK)
        self.assertEqual((guard["path"], guard["policy"]), ("${local.ci.root.path}", "${data.aws_iam_policy_document.ai_node_guard.json}"))
        attached = body("aws_iam_role_policy_attachment.ai_node_guard", ROOT_STACK)
        self.assertEqual(attached["for_each"], {role: f"${{aws_iam_role.{role}.name}}" for role in TheFixedLayer.CI_ROLES})
        self.assertEqual(attached["policy_arn"], "${aws_iam_policy.ai_node_guard.arn}")
        detach = iam_statements()["NeverDetachTheFixedLayersPolicies"]
        self.assertEqual((detach["effect"], detach["actions"], detach["resources"]), ("Deny", ["iam:DetachRolePolicy"], ["*"]))
        self.assertEqual(detach["condition"], [{"test": "ArnLike", "variable": "iam:PolicyARN", "values": ["${local.root_policies}"]}])
        for sid in ("NeverTheRoot", "NeverTheCiRolesThemselves"):
            self.assertEqual(ceiling()[sid]["effect"], "Deny", sid)

    def test_the_guard_refuses_every_shell_every_other_document_and_the_role_to_anyone_but_ssm(self) -> None:
        cap = statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)
        shell = cap["NoShellAndNoDocumentWrites"]
        self.assertEqual((shell["effect"], shell["resources"]), ("Deny", ["*"]))
        # A maintenance window's task and a change request run commands on a node as well.
        for call in ("ssm:SendCommand", "ssm:StartSession", "ssm:StartAutomationExecution", "ssm:UpdateDocument", "ssm:CreateDocument",
                     "ssm:RegisterTaskWithMaintenanceWindow", "ssm:UpdateMaintenanceWindowTask", "ssm:StartChangeRequestExecution"):
            self.assertIn(call, shell["actions"])
        only = cap["AnAssociationRunsOnlyTheAiNodesDocument"]
        self.assertEqual(only["not_resources"][0], "${local.ai_node_document}")
        self.assertEqual({resource.rsplit(":", 1)[1] for resource in only["not_resources"][1:]}, {"managed-instance/*", "association/*"})
        passed = cap["TheAiNodeRoleGoesOnlyToSystemsManager"]
        self.assertEqual((passed["actions"], passed["resources"]), (["iam:PassRole"], ["${local.ai_node_role}"]))
        self.assertEqual(passed["condition"], [{"test": "StringNotEquals", "variable": "iam:PassedToService", "values": ["ssm.amazonaws.com"]}])
        self.assertEqual((cap["NoParametersByPath"]["actions"], cap["NoParametersByPath"]["resources"]), (["ssm:GetParametersByPath"], ["*"]))
        keys = cap["NeverTheGatewayKeys"]
        self.assertEqual((keys["effect"], keys["resources"]), ("Deny", ["${local.ai_node_params}/keys", "${local.ai_node_params}/keys/*"]))
        for call in ("ssm:GetParameter", "ssm:GetParameters", "ssm:GetParametersByPath", "ssm:GetParameterHistory", "ssm:PutParameter"):
            self.assertIn(call, keys["actions"])
        # And the other way round: no other role goes to Systems Manager, so no activation registers a machine with one.
        only_node = cap["SystemsManagerGetsOnlyTheAiNodeRole"]
        self.assertEqual((only_node["effect"], only_node["actions"], only_node["not_resources"]), ("Deny", ["iam:PassRole"], ["${local.ai_node_role}"]))
        self.assertEqual(only_node["condition"], [{"test": "StringEquals", "variable": "iam:PassedToService", "values": ["ssm.amazonaws.com"]}])
        # Both layers name the role and the document by the same expression over the contract's ci.ai_node.
        for name in ("local.ai_node", "local.ai_node_role", "local.ai_node_document"):
            self.assertEqual(body(name, ROOT_STACK), body(name, CI_STACK), name)

    def test_no_role_the_stacks_make_steps_around_the_guard(self) -> None:
        # A role the apply makes carries the workload boundary, not the guard: the boundary refuses it the same shell,
        # documents, associations, activations and the node's role.
        boundary = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)
        shell = boundary["NoSystemsManagerShellOrNodeChange"]
        self.assertEqual((shell["effect"], shell["resources"]), ("Deny", ["*"]))
        guard = statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)
        self.assertLessEqual(set(guard["NoShellAndNoDocumentWrites"]["actions"]), set(shell["actions"]))
        self.assertLessEqual(set(guard["AnAssociationRunsOnlyTheAiNodesDocument"]["actions"]) | {"ssm:CreateActivation"}, set(shell["actions"]))
        role = boundary["NoAiNodeRole"]
        self.assertEqual((role["effect"], role["actions"], role["resources"]), ("Deny", ["iam:PassRole"], ["${local.ai_node_role}"]))

    def test_the_apply_role_only_registers_the_node_and_associates_its_document(self) -> None:
        node = statements("data.aws_iam_policy_document.apply_node", CI_STACK)
        self.assertEqual(set(node), {"AssociateOnlyTheAiNodesDocument", "RegisterTheAiNode", "HandTheNodeRoleToSystemsManager",
                                     "TagTheAiNodesActivationAndAssociation", "UntagTheAiNodesAssociation"})
        tag = node["TagTheAiNodesActivationAndAssociation"]
        self.assertEqual((tag["actions"], tag["condition"][0]["variable"]), (["ssm:AddTagsToResource"], "aws:RequestTag/project"))
        self.assertEqual(node["AssociateOnlyTheAiNodesDocument"]["resources"][0], "${local.ai_node_document}")
        self.assertEqual(node["HandTheNodeRoleToSystemsManager"]["condition"],
                         [{"test": "StringEquals", "variable": "iam:PassedToService", "values": ["ssm.amazonaws.com"]}])

class TheParametersAndTheirKey(unittest.TestCase):
    def test_the_roles_ssm_calls_are_the_parameters_alone(self) -> None:
        for role in ("plan", "apply"):
            ssm = [action for action in role_allowed(role) if action.startswith("ssm:")]
            self.assertLessEqual(set(ssm), SSM_CALLS, role)
            for shell in ("ssm:SendCommand", "ssm:StartSession", "ssm:StartAutomationExecution"):
                self.assertEqual([action for action in role_allowed(role) if fnmatch.fnmatchcase(shell, action)], [], role)
        writes = role_statements("apply")["WriteTheStacksParameters"]
        self.assertEqual(writes["resources"], "${local.managed_parameters}")

    def test_no_iam_statement_grants_a_key_s_cryptography(self) -> None:
        for document in ("plan", "apply"):
            for sid, statement in role_statements(document).items():
                if statement.get("effect", "Allow") != "Allow":
                    continue
                granted = [call for call in KEY_CRYPTOGRAPHY for action in statement.get("actions", [])
                           if fnmatch.fnmatchcase(call, action)]
                if sid == "LetTheServicesUseTheirKeys":
                    # RDS, Secrets Manager and AWS Backup's grants on the account's AWS managed keys, through those
                    # services only.
                    self.assertEqual(granted, ["kms:CreateGrant"])
                    [via] = statement["condition"]
                    self.assertEqual((via["test"], via["variable"]), ("StringEquals", "kms:ViaService"))
                    continue
                self.assertEqual(granted, [], f"{document} {sid}")

    def test_a_key_is_made_with_the_project_s_tag_and_kept_while_it_carries_it(self) -> None:
        apply = role_statements("apply")
        project = {"test": "StringEquals", "variable": "aws:RequestTag/project", "values": ["${local.contract.tags.project}"]}
        made = apply["MakeKeysOnlyWithTheProjectsTag"]
        self.assertEqual(sorted(made["actions"]), ["kms:CreateKey", "kms:TagResource"])
        self.assertIn(project, made["condition"])
        kept = apply["KeepTheProjectsKeys"]
        self.assertEqual(kept["condition"], [{**project, "variable": "aws:ResourceTag/project"}])
        self.assertEqual(kept["resources"], ["arn:aws:kms:${local.region}:${local.account}:key/*"])
        self.assertEqual(apply["NameTheProjectsKeys"]["resources"], "${local.managed_aliases}")
        for sid, statement in apply.items():
            if statement.get("effect", "Allow") == "Allow" and "kms:CreateKey" in statement.get("actions", []):
                self.assertEqual(sid, "MakeKeysOnlyWithTheProjectsTag")

    def test_every_key_policy_of_a_ci_stack_lets_only_this_account_in(self) -> None:
        # The apply role writes the key policies the stacks make (a resource policy, like the sharing calls it is
        # refused), so the pull request holds each one to this account: the account's root manages the key and
        # does no cryptography (no lockout, no delegation of use to IAM), and every other statement admits named
        # roles of this account by aws:PrincipalArn (no principal outside it, and none whose existence the key
        # policy would check before the stack that makes it applies) and only through a service (kms:ViaService).
        lockout = ceiling()["NoKeyPolicyLockoutBypass"]
        self.assertEqual((lockout["effect"], lockout["condition"]), ("Deny", [{"test": "Bool", "variable": "kms:BypassPolicyLockoutSafetyCheck", "values": ["true"]}]))
        account = re.compile(r"^arn:aws:iam::\$\{local\.(account|contract\.account\.id)\}:")
        for name, stack in ci_stacks().items():
            stack_dir = directory(stack)
            resources = aws_stack.stack(stack_dir)["resource"]
            # A key's policy is its own block's, held below: no other way to write one or to hand its use out.
            for other in ("aws_kms_key_policy", "aws_kms_grant", "aws_kms_replica_key", "aws_kms_external_key", "aws_kms_replica_external_key"):
                self.assertNotIn(other, resources, f"{name}: a key policy or grant outside aws_kms_key")
            for address, key in resources.get("aws_kms_key", {}).items():
                where = f"{name}: aws_kms_key.{address}"
                self.assertNotIn("bypass_policy_lockout_safety_check", key, where)
                self.assertIn("policy", key, f"{where}: without a policy AWS's default hands the key's use to IAM")
                [document] = re.fullmatch(r"\$\{(data\.aws_iam_policy_document\.[a-z0-9_]+)\.json\}", key["policy"]).groups()
                policy = body(document, stack_dir)
                found = list(policy.get("statement", [])) + [content for block in policy.get("dynamic", {}).get("statement", [])
                                                             for content in block["content"]]
                for statement in found:
                    self.assertEqual(statement.get("effect", "Allow"), "Allow", where)
                    [principal] = statement["principals"]
                    self.assertEqual(principal["type"], "AWS", where)
                    if principal["identifiers"] != ["*"]:
                        [root] = principal["identifiers"]
                        self.assertRegex(root, account, where)
                        self.assertTrue(root.endswith(":root"), where)
                        used = [call for call in KEY_CRYPTOGRAPHY for action in statement["actions"] if fnmatch.fnmatchcase(call, action)]
                        if used:
                            # A use handed to IAM (decision E, 2026-12-04): decryption only, only for roles of this account
                            # by aws:PrincipalArn and only through a service.
                            self.assertEqual(used, ["kms:Decrypt"], where)
                            delegated = {condition["variable"]: condition for condition in statement["condition"]}
                            self.assertEqual(delegated["aws:PrincipalArn"]["test"], "ArnLike", where)
                            for value in delegated["aws:PrincipalArn"]["values"]:
                                self.assertRegex(value, account, where)
                                self.assertIn(":role/", value.replace("${local.platform.ecs.run_role_path}", "/"), where)
                            self.assertEqual(delegated["kms:ViaService"]["test"], "StringEquals", where)
                        continue
                    conditions = {condition["variable"]: condition for condition in statement["condition"]}
                    who = conditions["aws:PrincipalArn"]
                    self.assertEqual(who["test"], "ArnEquals", where)
                    for value in who["values"]:
                        self.assertRegex(value, account, where)
                    if key.get("key_usage") == "SIGN_VERIFY" and set(statement["actions"]) <= SIGNING:
                        # A signing key (root ADR-0642: the audit witness) is used by its one role directly; no service
                        # stands between cosign and KMS. Only signing and its public half, never decryption.
                        self.assertEqual(len(who["values"]), 1, where)
                        continue
                    if statement["actions"] == ["kms:Decrypt"] and "kms:EncryptionAlgorithm" in conditions:
                        # An RSA key's private half (W130c: the owner's password's move, infra/aws owner-password.tf):
                        # the host encrypts to its public half and its one role decrypts directly, no service between,
                        # and only with the RSA algorithm the contract names (never a symmetric key's).
                        self.assertEqual(len(who["values"]), 1, where)
                        self.assertEqual(conditions["kms:EncryptionAlgorithm"]["test"], "StringEquals", where)
                        continue
                    self.assertEqual(conditions["kms:ViaService"]["test"], "StringEquals", where)


class TheRolesCoverWhatTheStacksDeclare(unittest.TestCase):
    def test_every_type_s_service_is_written_by_the_apply(self) -> None:
        # Reading is ReadOnlyAccess's, every service's (TheReadsUnderReadOnlyAccess).
        writes = {action.split(":")[0] for action in role_allowed("apply")}
        for name, stack in ci()["stacks"].items():
            parsed = aws_stack.stack(directory(stack))
            for kind in ("resource", "data", "ephemeral"):
                for type_ in parsed[kind]:
                    if not type_.startswith("aws_"):
                        continue
                    service = service_of(type_)
                    if service is None:
                        continue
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
        written = role_statements("apply")["WriteTheStatesCiApplies"]
        self.assertEqual(written["actions"], ["s3:PutObject", "s3:DeleteObject"])
        self.assertEqual(written["resources"], '${[for key in local.ci_state_keys : "${local.state_bucket}/${dirname(key)}/*"]}')
        self.assertIn("local.ci_stacks", body("local.ci_state_keys", CI_STACK))
        self.assertNotIn(ci()["state_key"].split("/")[0], [key.split("/")[0] for key in keys])
        self.assertEqual(len({key.split("/")[0] for key in keys}), len(keys), "two ci stacks share a state directory")

    def test_the_apply_role_never_touches_the_ci_identity_or_lifts_a_boundary(self) -> None:
        apply = role_statements("apply")
        # The CI identity is the ceiling's to hold for every CI role (TheFixedLayer): its fixed layer, the CI's roles,
        # and the CI's policies and state, which only the IAM pipeline role writes.
        for sid in ("NeverTheRoot", "NeverTheCiRolesThemselves", "OnlyTheIamPipelineChangesTheCi"):
            self.assertEqual(ceiling()[sid]["effect"], "Deny", sid)
        self.assertIn("iam:DeleteRolePermissionsBoundary", ceiling()["NeverLiftABoundaryOrMakeAUserOrAKey"]["actions"])
        trust = apply["NeverATrustOrAnAssume"]
        self.assertEqual((trust["effect"], trust["actions"]), ("Deny", ["iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity"]))
        self.assertNotIn("iam:UpdateAssumeRolePolicy", role_allowed("apply"))
        made = apply["MakeRolesOnlyUnderTheBoundary"]
        self.assertEqual(made["condition"], [{"test": "StringEquals", "values": ["${local.workload_boundary}"], "variable": "iam:PermissionsBoundary"}])
        self.assertEqual(resolve(body("local.workload_boundary", CI_STACK), CI_STACK), workload_boundary())
        self.assertIn("iam:CreateRole", made["actions"])
        for sid, statement in apply.items():
            iam = [action for action in statement.get("actions", []) if action.startswith("iam:") and not READ_VERB.match(action)]
            if statement.get("effect", "Allow") == "Allow" and iam:
                self.assertIn(statement["resources"], ("${local.managed_roles}", "${local.managed_policies}", "${local.rds_monitoring_roles}",
                                                       "${local.managed_instance_profiles}", ["*"], ["${local.ai_node_role}"]), sid)
        # An instance's profile (the NAT instance's, W128 L3) is held to the managed names like the roles.
        profiles = body("local.managed_instance_profiles", CI_STACK)
        self.assertIn("local.ci.managed_names", profiles)
        self.assertIn(":instance-profile/${name}-*", profiles)
        # The one PassRole with no service condition names only the roles RDS is handed for Enhanced Monitoring.
        self.assertEqual((apply["HandRdsItsMonitoringRoles"]["actions"], apply["HandRdsItsMonitoringRoles"]["resources"]),
                         (["iam:PassRole"], "${local.rds_monitoring_roles}"))
        monitoring = body("local.rds_monitoring_roles", CI_STACK)
        self.assertIn("-rds-monitoring", monitoring)
        self.assertIn("local.ci.managed_names", monitoring)

    def test_the_boundary_refuses_identity_writes_the_organization_and_the_states(self) -> None:
        boundary = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)
        self.assertEqual(boundary["NoIdentityWrites"]["actions"], "${local.identity_writes}")
        writes = body("local.identity_writes", ROOT_STACK)
        for action in ("iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:UpdateAssumeRolePolicy", "iam:DeleteRolePermissionsBoundary", "iam:CreateAccessKey"):
            self.assertTrue(any(fnmatch.fnmatchcase(action, pattern) for pattern in writes), action)
        self.assertFalse(any(fnmatch.fnmatchcase("iam:PassRole", pattern) for pattern in writes))
        self.assertEqual(boundary["NoState"]["resources"], ["${local.state_bucket}", "${local.state_bucket}/*"])
        self.assertEqual(boundary["NoOrganizationOrAccount"]["actions"], ["account:*", "organizations:*"])

    def test_every_role_of_a_ci_stack_carries_the_boundary(self) -> None:
        boundary = workload_boundary()
        made = body("aws_iam_policy.workload_boundary", ROOT_STACK)
        self.assertEqual((made["name"], made["path"]), ("${local.ci.boundary}", "${local.ci.path}"))
        for name, stack in ci_stacks().items():
            stack_dir = directory(stack)
            self.assertEqual(resolve(body("local.workload_boundary", stack_dir), stack_dir, stack.get("environment")), boundary, name)
            for address, block in aws_stack.stack(stack_dir)["resource"]["aws_iam_role"].items():
                self.assertEqual(block.get("permissions_boundary"), "${local.workload_boundary}", f"{name}: aws_iam_role.{address}")

    def test_every_role_of_a_ci_stack_is_assumed_only_by_an_aws_service(self) -> None:
        for name, stack in ci_stacks().items():
            stack_dir = directory(stack)
            for address, block in aws_stack.stack(stack_dir)["resource"]["aws_iam_role"].items():
                [document] = re.fullmatch(r"\$\{(data\.aws_iam_policy_document\.[a-z0-9_]+)(?:\[0\])?\.json\}", block["assume_role_policy"]).groups()
                for statement in body(document, stack_dir)["statement"]:
                    self.assertEqual(statement.get("effect", "Allow"), "Allow")
                    for principal in statement["principals"]:
                        self.assertEqual(principal["type"], "Service", f"{name}: aws_iam_role.{address} trusts {principal}")
                        self.assertLessEqual(set(principal["identifiers"]), TRUSTED_SERVICES, f"{name}: aws_iam_role.{address}")

    def test_a_backup_stays_in_the_account(self) -> None:
        # W130 security review: backup:* would let a merged change start a copy, lock a vault, delete a recovery point
        # or open a vault to another account; a plan's copy_action names any vault. The apply role names its backup
        # actions, the sharing calls are refused, and the boundary of the role AWS Backup copies with keeps every
        # copy in this account.
        apply = role_statements("apply")
        backups = [action for statement in apply.values() if statement.get("effect", "Allow") == "Allow"
                   for action in statement.get("actions", []) if action.startswith("backup:")]
        self.assertNotIn("backup:*", backups)
        for call in ("backup:StartCopyJob", "backup:StartBackupJob", "backup:StartRestoreJob", "backup:DeleteRecoveryPoint",
                     "backup:PutBackupVaultLockConfiguration", "backup:UpdateRecoveryPointLifecycle"):
            self.assertEqual([action for action in backups if fnmatch.fnmatchcase(call, action)], [], call)
        sharing = ci()["sharing"]
        for call in ("backup:PutBackupVaultAccessPolicy", "backup:PutBackupVaultSharingPolicy", "backup:CreateRestoreAccessBackupVault"):
            self.assertIn(call, sharing)
        boundary = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)
        copy = boundary["NoBackupCopyOutOfTheAccount"]
        self.assertEqual((copy["effect"], copy["actions"]), ("Deny", ["backup:CopyFromBackupVault"]))
        self.assertEqual(copy["condition"], [{"test": "ForAnyValue:StringNotLike", "variable": "backup:CopyTargets",
                                              "values": ["arn:aws:backup:*:${local.account}:backup-vault:*"]}])
        unnamed = boundary["NoBackupCopyWithoutADestination"]
        self.assertEqual((unnamed["effect"], unnamed["actions"]), ("Deny", ["backup:CopyFromBackupVault"]))
        self.assertEqual(unnamed["condition"], [{"test": "Null", "variable": "backup:CopyTargets", "values": ["true"]}])
        # Every copy a plan of the platform's stack makes goes to a vault of the same stack.
        for plan in aws_stack.stack(PLATFORM / "infra" / "aws")["resource"].get("aws_backup_plan", {}).values():
            for rule in plan["rule"] if isinstance(plan["rule"], list) else [plan["rule"]]:
                copies = rule.get("copy_action", [])
                for action in copies if isinstance(copies, list) else [copies]:
                    self.assertRegex(action["destination_vault_arn"], r"^\$\{aws_backup_vault\.[a-z_]+\.arn\}$")

    def test_neither_the_apply_role_nor_a_bounded_role_shares_a_resource_or_the_state_bucket_s_settings(self) -> None:
        apply = role_statements("apply")
        boundary = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)
        # One list for both boundaries, the contract's: the ceiling every CI role carries and the workload boundary.
        self.assertEqual((ceiling()["NoSharing"]["effect"], ceiling()["NoSharing"]["actions"]), ("Deny", "${local.ci.sharing}"))
        self.assertTrue(boundary["NoSharing"]["actions"].startswith("${concat(local.ci.sharing, "), boundary["NoSharing"]["actions"])
        sharing = ci()["sharing"]
        for call in ("lambda:AddPermission", "lambda:CreateFunctionUrlConfig", "rds:ModifyDBSnapshotAttribute", "events:PutPermission", "sns:AddPermission"):
            self.assertIn(call, sharing)
        # The state bucket's settings: the ceiling refuses them to every CI role, the apply role among them.
        settings = ceiling()["NeverTheStateBucketSettings"]
        self.assertEqual((settings["effect"], settings["resources"]), ("Deny", ["${local.state_bucket}"]))
        for call in ("s3:PutBucketPolicy", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning", "s3:PutLifecycleConfiguration", "s3:DeleteBucket"):
            self.assertIn(call, settings["actions"])
        # Bucket settings only on the stacks' own bucket by its name (root ADR-0642: the audit bucket), never a wildcard
        # that would reach the state bucket's (which the ceiling refuses besides).
        settings_statements = [statement for statement in apply.values() if statement.get("effect", "Allow") == "Allow"
                               and any(action.startswith("s3:PutBucket") for action in statement.get("actions", []))]
        self.assertEqual([statement["resources"] for statement in settings_statements], [["${local.audit_bucket}"]],
                         "the apply role keeps the state bucket's settings")

    def test_no_aws_stack_makes_a_user_or_a_key(self) -> None:
        for name, stack in ci()["stacks"].items():
            types = set(aws_stack.stack(directory(stack))["resource"])
            self.assertEqual({t for t in types if t.startswith(("aws_iam_user", "aws_iam_access_key", "aws_iam_group"))}, set(), name)


class EveryAwsStackKeepsItsStateAndItsAccount(unittest.TestCase):
    """2026-12-05 (W132, before the second pull request was pushed): a cleanup cut infra/aws-ci's terraform and provider
    blocks with the one-off blocks around them; tofu validate and every test passed (the parser did not read those
    blocks), and only a plan failed ("Unsetting the previously set backend"). An apply would have written a new, empty
    state on the runner and made every CI role again."""

    def test_every_aws_stack_keeps_its_state_in_the_contract_s_bucket_under_its_key_and_pins_the_account(self) -> None:
        expected = {name: (stack, ci()["state_key"] if stack["dir"] == "infra/aws-ci" else
                           lakekeeper(stack["environment"])["state_key"] if "environment" in stack else contract()["state"]["key"])
                    for name, stack in ci()["stacks"].items()}
        expected["ci-root"] = ({"dir": ci()["root"]["dir"]}, ci()["root"]["state_key"])
        for name, (stack, key) in expected.items():
            stack_dir, environment = directory(stack), stack.get("environment")
            parsed = aws_stack.stack(stack_dir)
            [backend] = [block["backend"]["s3"] for block in parsed["terraform"] if "backend" in block]
            [s3] = backend
            self.assertEqual(resolve(s3["bucket"], stack_dir, environment), contract()["state"]["bucket"], name)
            self.assertEqual(resolve(s3["key"], stack_dir, environment), key, name)
            self.assertEqual([resolve(value, stack_dir, environment) for value in s3["allowed_account_ids"]], [contract()["account"]["id"]], name)
            self.assertEqual((s3["use_lockfile"], s3["encrypt"]), (True, True), name)
            [aws] = parsed["provider"]["aws"]
            self.assertEqual([resolve(value, stack_dir, environment) for value in aws["allowed_account_ids"]], [contract()["account"]["id"]], name)
        self.assertEqual(len({key for _, key in expected.values()}), len(expected), "two stacks share a state key")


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


WORKFLOWS = ROOT / ".github" / "workflows"
CONFIGURE = "aws-actions/configure-aws-credentials@"


def workflow(name: str) -> dict:
    return aws_stack.yaml_file(WORKFLOWS / name)


def assumed(job: dict) -> list[dict]:
    return [step["with"] for step in job["steps"] if str(step.get("uses", "")).startswith(CONFIGURE)]


def role_arn(role: str) -> str:
    return f"arn:aws:iam::{contract()['account']['id']}:role{ci()['path']}{ci()[role]['role']}"


class TheWorkflowsAssumeTheContractsRoles(unittest.TestCase):
    def test_the_plan_job_assumes_the_plan_role_and_nothing_else_does(self) -> None:
        jobs = workflow("aws-plan.yml")["jobs"]
        [plan] = assumed(jobs["plan"])
        self.assertEqual((plan["role-to-assume"], plan["aws-region"]), (role_arn("plan"), contract()["region"]))
        self.assertLessEqual(int(plan["role-duration-seconds"]), ci()["plan"]["session_minutes"] * 60)
        self.assertLess(jobs["plan"]["timeout-minutes"], ci()["plan"]["session_minutes"])
        self.assertEqual([job_id for job_id, job in jobs.items() if job_id != "plan" and assumed(job)], [])

    def test_the_nightly_read_only_access_check_and_its_alert_assume_the_alarm_role(self) -> None:
        # Its own scheduled workflow, not aws-plan.yml, whose terminal job gates pull requests (W133).
        jobs = workflow("read-only-access.yml")["jobs"]
        alarm = role_arn("alarm")
        for job_id in ("check", "alert"):
            self.assertEqual([step["role-to-assume"] for step in assumed(jobs[job_id])], [alarm])
            self.assertEqual(jobs[job_id]["environment"], "ci-alarm")
        self.assertEqual([job_id for job_id, job in jobs.items() if job_id not in ("check", "alert") and assumed(job)], [])

    def test_each_stack_ci_applies_has_its_own_job_in_the_environment(self) -> None:
        jobs = workflow("aws-apply.yml")["jobs"]
        expected = {name: f"apply {name}" for name in ci_stacks()}
        for job_id in expected:
            job = jobs[job_id]
            [apply] = assumed(job)
            self.assertEqual(job["environment"], ci()["environment"], job_id)
            self.assertEqual(apply["role-to-assume"], role_arn("apply"), job_id)
            self.assertEqual(job["concurrency"], {"group": f"aws-apply-{job_id.removesuffix('-identity')}", "cancel-in-progress": False}, job_id)
            self.assertLess(job["timeout-minutes"], ci()["apply"]["session_minutes"], job_id)
            self.assertLessEqual(int(apply["role-duration-seconds"]), ci()["apply"]["session_minutes"] * 60, job_id)
            runs = " ".join(str(step.get("run", "")) for step in job["steps"])
            self.assertIn(f"aws-stack.py {expected[job_id]}", runs, job_id)
        self.assertEqual({job_id for job_id, job in jobs.items() if assumed(job)},
                         set(expected) | {"lakekeeper-canary", "lakekeeper-dev-files", "ci", "ci-check", "ci-rollback", "ci-root"})

    def test_a_stack_runs_after_the_one_it_names(self) -> None:
        jobs = workflow("aws-apply.yml")["jobs"]
        for name, stack in ci_stacks().items():
            needs = jobs[name]["needs"]
            self.assertIn("target", needs, name)
            if "after" in stack:
                # The order only: a failed earlier stack does not skip this one (W131).
                self.assertIn(stack["after"], needs, name)
                self.assertIn("!cancelled()", jobs[name]["if"], name)

    def test_every_stack_runs_after_the_ci_s_own_permissions_whatever_their_result(self) -> None:
        # Root ADR-0640 D3: the CI's permissions first, so a stack that needs a new grant gets it in the same run; the
        # order only, so a failed apply of them skips nothing.
        jobs = workflow("aws-apply.yml")["jobs"]
        for job_id, job in jobs.items():
            if job_id in ("target", "ci", "ci-check", "ci-rollback", "ci-root"):
                continue
            ancestors, queue = set(), list(job["needs"])
            while queue:
                need = queue.pop()
                if need not in ancestors:
                    ancestors.add(need)
                    queue.extend(jobs[need].get("needs", []))
            self.assertIn("ci", ancestors, job_id)
            if "ci" in job["needs"]:
                self.assertIn("!cancelled()", job["if"], job_id)


def iam_role_arn() -> str:
    return f"arn:aws:iam::{contract()['account']['id']}:role{ci()['root']['path']}{ci()['iam']['role']}"


class TheCiPipelineJobs(unittest.TestCase):
    """Root ADR-0640: the jobs of the IAM pipeline's environment run infra/aws-ci and the fixed layer's plan alone (no
    other stack's third-party providers hold a token that role trusts); the self-check runs in main's apply environment
    as the plan role, and its failure rolls the CI's permissions back in a fresh job."""

    def jobs(self) -> dict:
        return workflow("aws-apply.yml")["jobs"]

    def runs(self, job: dict) -> str:
        return " ".join(str(step.get("run", "")) for step in job["steps"])

    def test_the_iam_pipeline_s_jobs_assume_its_role_and_run_nothing_else(self) -> None:
        commands = {"ci": ["aws-stack.py apply ci --github-output", "aws-stack.py notify ci "],
                    "ci-rollback": ["aws-stack.py rollback ci --commit", "aws-stack.py notify ci "],
                    "ci-root": ["aws-stack.py plan ci-root --no-lock --require-no-changes", "aws-stack.py notify ci-root "]}
        jobs = self.jobs()
        self.assertEqual({job_id for job_id, job in jobs.items() if job.get("environment") == ci()["iam"]["environment"]}, set(commands))
        for job_id, wanted in commands.items():
            job = jobs[job_id]
            self.assertEqual([step["role-to-assume"] for step in assumed(job)], [iam_role_arn()], job_id)
            self.assertLessEqual(int(assumed(job)[0]["role-duration-seconds"]), ci()["iam"]["session_minutes"] * 60, job_id)
            self.assertLess(job["timeout-minutes"], ci()["iam"]["session_minutes"], job_id)
            stack_calls = [step["run"] for step in job["steps"] if "aws-stack.py" in str(step.get("run", ""))]
            for call in stack_calls:
                self.assertTrue(any(command in call for command in wanted), f"{job_id}: {call}")
            for command in wanted:
                self.assertIn(command, self.runs(job), job_id)
            # Nothing but this commit's own scripts (the declared artifacts, root ADR-0418) and those stacks: no other
            # stack's providers or modules.
            others = [step.get("uses") for step in job["steps"] if step.get("uses") and not str(step["uses"]).startswith(("actions/checkout@", CONFIGURE))]
            self.assertEqual(others, [], job_id)
        self.assertEqual(jobs["ci"]["outputs"], {"changes": "${{ steps.apply.outputs.changes }}",
                                                 "previous": "${{ steps.apply.outputs.previous }}"})
        # The CI's own permissions come from main's HEAD, never the release (W133, 2026-12-09: a release older than an
        # applied fix put the older permissions back): no ref, and the history the record is compared against.
        for job_id in ("ci", "ci-rollback"):
            [checkout] = [step for step in jobs[job_id]["steps"] if str(step.get("uses", "")).startswith("actions/checkout@")]
            self.assertNotIn("ref", checkout["with"], job_id)
            self.assertEqual(checkout["with"]["fetch-depth"], 0, job_id)
        self.assertIn("--github-output", self.runs(jobs["ci"]))
        self.assertEqual(jobs["ci"]["concurrency"], jobs["ci-rollback"]["concurrency"])

    def test_the_ci_s_own_jobs_run_on_every_run_of_main_whatever_release_applies(self) -> None:
        # W133, 2026-12-09: runs 48203570093, 48203587351 and 48205438275 chose no release (the newest predated the
        # workflow), so the CI's apply, gated on the release, was skipped, and an earlier run's rollback stayed applied.
        # The CI's own permissions run no image: none of their jobs waits on the release or reads its commit.
        jobs = self.jobs()
        for job_id in ("ci", "ci-check", "ci-rollback", "ci-root"):
            self.assertNotIn("target", jobs[job_id].get("needs", []), job_id)
            self.assertNotIn("needs.target", json.dumps(jobs[job_id]), job_id)
            [checkout] = [step for step in jobs[job_id]["steps"] if str(step.get("uses", "")).startswith("actions/checkout@")]
            self.assertNotIn("ref", checkout["with"], f"{job_id} checks out main's HEAD")
        for job_id in ("ci", "ci-root"):
            self.assertEqual(jobs[job_id]["if"], "${{ github.ref == 'refs/heads/main' }}", job_id)
        # The self-check plans HEAD with the newest release's images, as a pull request's plan does.
        self.assertIn("aws-stack.py check-plans --commit newest", self.runs(jobs["ci-check"]))
        self.assertEqual(jobs["ci-check"]["steps"][0]["with"]["fetch-depth"], 0)

    def test_the_self_check_plans_every_stack_as_the_plan_role_in_main_s_apply_environment(self) -> None:
        job = self.jobs()["ci-check"]
        self.assertEqual(job["environment"], ci()["environment"])
        self.assertEqual(job["needs"], ["ci"])
        self.assertEqual(job["if"], "${{ needs.ci.outputs.changes == 'true' }}")
        self.assertEqual([step["role-to-assume"] for step in assumed(job)], [role_arn("plan")])
        self.assertIn("aws-stack.py check-plans --commit", self.runs(job))

    def test_a_failed_self_check_rolls_the_ci_s_permissions_back_and_fails(self) -> None:
        job = self.jobs()["ci-rollback"]
        self.assertEqual(job["needs"], ["ci", "ci-check"])
        # Back to what was last applied, which the ci job read from the state before its apply.
        [back] = [step for step in job["steps"] if "aws-stack.py rollback ci" in str(step.get("run", ""))]
        self.assertIn('--to "$PREVIOUS"', back["run"])
        self.assertEqual(back["env"]["PREVIOUS"], "${{ needs.ci.outputs.previous }}")
        self.assertEqual(job["if"], "${{ !cancelled() && needs.ci-check.result == 'failure' }}")
        [checkout] = [step for step in job["steps"] if str(step.get("uses", "")).startswith("actions/checkout@")]
        self.assertEqual(checkout["with"]["fetch-depth"], 0, "the rollback reads an earlier commit")
        [rollback] = [step for step in job["steps"] if "aws-stack.py rollback ci" in str(step.get("run", ""))]
        self.assertTrue(rollback["run"].rstrip().endswith("exit 1"), "the rolled-back run fails, which the alarm tells")
        # No newer apply of infra/aws-ci can come between this run's apply and its rollback (2026-12-05 review): one run of
        # the workflow at a time on main, never cancelled while it runs.
        whole = workflow("aws-apply.yml")["concurrency"]
        self.assertEqual(whole, {"group": "${{ github.workflow }}-${{ github.ref }}", "cancel-in-progress": "${{ github.event_name == 'pull_request' }}"})



class TheLakekeeperCanary(unittest.TestCase):
    """Root ADR-0633: the dev rig's canary as a job of main's environment, with one role for its one secret."""

    def test_the_canary_job_plans_prod_then_reads_its_secret_only_when_prod_changes(self) -> None:
        job = workflow("aws-apply.yml")["jobs"]["lakekeeper-canary"]
        self.assertEqual(job["environment"], ci()["environment"])
        self.assertEqual(job["concurrency"], {"group": "aws-apply-lakekeeper-canary", "cancel-in-progress": False})
        roles = [step["with"]["role-to-assume"] for step in job["steps"] if str(step.get("uses", "")).startswith(CONFIGURE)]
        self.assertEqual(roles, [role_arn("apply"), role_arn("canary"), role_arn("apply")])
        canary_role = next(step for step in job["steps"] if step.get("with", {}).get("role-to-assume") == role_arn("canary"))
        self.assertEqual(canary_role["if"], "${{ contains(fromJSON(steps.prod.outputs.changed), 'terraform_data.canary_inputs') }}")
        self.assertLessEqual(int(canary_role["with"]["role-duration-seconds"]), ci()["canary"]["session_minutes"] * 60)
        plan = next(step for step in job["steps"] if step.get("id") == "prod")
        self.assertIn("aws-stack.py plan lakekeeper-prod", plan["run"])
        self.assertIn("--github-output", plan["run"])
        run = next(step for step in job["steps"] if "lakekeeper-canary.py up" in str(step.get("run", "")))
        self.assertEqual(run["if"], "${{ contains(fromJSON(steps.prod.outputs.changed), 'terraform_data.canary_inputs') }}")
        # The credential is masked before anything uses it, and the run is always taken down.
        script = run["run"]
        self.assertLess(script.index("::add-mask::$credential"), script.index("lakekeeper-canary.py up"))
        self.assertLess(script.index("trap 'python3 scripts/ci/lakekeeper-canary.py down' EXIT"), script.index("lakekeeper-canary.py up"))
        self.assertIn("canary.sh", script)

    def test_the_retired_rig_s_files_go_after_its_destroy_with_the_canary_role_alone(self) -> None:
        job = workflow("aws-apply.yml")["jobs"]["lakekeeper-dev-files"]
        self.assertIn("lakekeeper-dev", job["needs"])
        self.assertEqual([step["role-to-assume"] for step in assumed(job)], [role_arn("canary")])
        script = " ".join(str(step.get("run", "")) for step in job["steps"])
        self.assertLess(script.index("::add-mask::$credential"), script.index("lakekeeper-canary.py purge-retired"))

    def test_prod_applies_after_the_canary(self) -> None:
        jobs = workflow("aws-apply.yml")["jobs"]
        self.assertIn("lakekeeper-canary", jobs["lakekeeper-prod"]["needs"])
        self.assertNotIn("lakekeeper-dev", jobs["lakekeeper-prod"]["needs"])

    def test_prod_applies_only_when_the_canary_s_plan_of_prod_changes_anything(self) -> None:
        # W128b (2026-12-04): prod's apply took 6 minutes on every release (a snapshot and a reconcile run) although
        # only the release image's digest had changed; the reconciler now takes an image only with the canary's inputs.
        jobs = workflow("aws-apply.yml")["jobs"]
        self.assertEqual(jobs["lakekeeper-canary"]["outputs"], {"prod_changes": "${{ steps.prod.outputs.changes }}"})
        [applied] = [step for step in jobs["lakekeeper-prod"]["steps"] if "aws-stack.py apply lakekeeper-prod" in str(step.get("run", ""))]
        self.assertEqual(applied["if"], "${{ needs.lakekeeper-canary.outputs.prod_changes == 'true' }}")

    def test_the_canary_role_trusts_main_s_environment_and_reads_only_its_slot(self) -> None:
        role = body("aws_iam_role.canary", ROOT_STACK)
        self.assertEqual((role["name"], role["path"]), ("${local.ci.canary.role}", "${local.ci.path}"))
        self.assertEqual(role["assume_role_policy"], "${data.aws_iam_policy_document.apply_trust.json}")
        [statement] = body("data.aws_iam_policy_document.canary", CI_STACK)["statement"]
        self.assertEqual((statement["actions"], statement["resources"]),
                         (["secretsmanager:GetSecretValue"], ["${local.canary.secret_arn}"]))
        # The slot is the fixed layer's (root ADR-0640 D2).
        self.assertEqual(body("aws_secretsmanager_secret.canary_r2", ROOT_STACK)["name"], "${local.ci.canary.secret}")
        self.assertNotIn("aws_secretsmanager_secret", aws_stack.stack(CI_STACK)["resource"])

    def test_the_slot_lets_no_one_but_the_canary_read_it(self) -> None:
        [deny] = body("data.aws_iam_policy_document.canary_r2", ROOT_STACK)["statement"]
        self.assertEqual((deny["effect"], deny["actions"]), ("Deny", ["secretsmanager:GetSecretValue"]))
        [condition] = deny["condition"]
        self.assertEqual((condition["test"], condition["variable"]), ("ArnNotEquals", "aws:PrincipalArn"))
        # The canary role by its ARN (infra/aws-ci canary.tf names it ci.canary.role under ci.path).
        self.assertEqual([resolve(value, ROOT_STACK) for value in condition["values"]],
                         [f"arn:aws:iam::{contract()['account']['id']}:role{ci()['path']}{ci()['canary']['role']}"])

    def test_the_slot_is_the_retired_rig_s_and_the_rig_keeps_it_out_of_its_destroy(self) -> None:
        canary = ci()["canary"]
        self.assertTrue(canary["secret_arn"].startswith(
            f"arn:aws:secretsmanager:{contract()['region']}:{contract()['account']['id']}:secret:{canary['secret']}-"))
        self.assertEqual(canary["secret"], f"{lakekeeper('dev')['name']}/r2-warehouse-credential")
        keep = ci()["stacks"]["lakekeeper-dev"]["retired"]["keep"]
        self.assertIn("aws_secretsmanager_secret.r2_warehouse_credential", keep)
        self.assertIn("aws_secretsmanager_secret_policy.r2_warehouse_credential", keep)



class TheEdgeRoles(unittest.TestCase):
    """W123's move off the data host (coordinator 2026-12-02): the Cloudflare deploys' role and the CI-health alarm's
    role, each assumed only by its own environment on main."""

    def test_each_role_trusts_its_own_environment_on_main_only(self) -> None:
        trust = body("data.aws_iam_policy_document.environment_trust", ROOT_STACK)
        self.assertEqual(trust["for_each"], "${toset([local.ci.cloudflare.environment, local.ci.alarm.environment, local.ci.audit.environment])}")
        [statement] = trust["statement"]
        subjects = [condition for condition in statement["condition"] if condition["variable"].endswith(":sub")]
        self.assertEqual(subjects, [{"test": "StringEquals", "variable": "${local.ci.oidc.issuer}:sub",
                                     "values": ["${local.subject}:environment:${each.key}"]}])
        for address, key in (("aws_iam_role.cloudflare", "cloudflare"), ("aws_iam_role.alarm", "alarm"), ("aws_iam_role.audit", "audit")):
            role = body(address, ROOT_STACK)
            self.assertEqual((role["name"], role["path"]), (f"${{local.ci.{key}.role}}", "${local.ci.path}"))
            self.assertEqual(role["assume_role_policy"],
                             f"${{data.aws_iam_policy_document.environment_trust[local.ci.{key}.environment].json}}")
            environment = ENVIRONMENTS[ci()[key]["environment"]]
            self.assertEqual(environment["branch_policies"], [{"name": "main", "type": "branch"}])
            self.assertFalse(environment["settings"]["can_admins_bypass"])

    def test_the_cloudflare_role_does_what_the_front_door_s_user_did_and_no_more(self) -> None:
        front_door = body("aws_iam_role_policy.cloudflare_front_door", CI_STACK)
        self.assertEqual(front_door["policy"], "${file(\"${path.module}/../../${local.cloudflare.apply_policy}\")}")
        self.assertTrue((PLATFORM / ci()["cloudflare"]["apply_policy"]).is_file())
        statements = {each["sid"]: each for each in body("data.aws_iam_policy_document.cloudflare", CI_STACK)["statement"]}
        self.assertEqual(statements["EncryptTheEdgeStacksState"]["actions"], ["kms:Encrypt", "kms:Decrypt", "kms:GenerateDataKey"])
        self.assertEqual(statements["EncryptTheEdgeStacksState"]["resources"], ["${data.aws_kms_alias.edge_state.target_key_arn}"])
        # The key is the fixed layer's; infra/aws-ci finds it by the alias the fixed layer names it with.
        self.assertNotIn("aws_kms_key", aws_stack.stack(CI_STACK)["resource"])
        self.assertEqual(body("data.aws_kms_alias.edge_state", CI_STACK)["name"], "${local.ci.cloudflare.state_key_alias}")
        self.assertEqual(body("aws_kms_alias.edge_state", ROOT_STACK)["name"], "${local.ci.cloudflare.state_key_alias}")
        self.assertEqual((statements["AskTheVendorForTheSmokesReadGrant"]["actions"],
                          statements["AskTheVendorForTheSmokesReadGrant"]["resources"]),
                         (["lambda:InvokeFunction"], ["${local.vend_alias}"]))
        self.assertEqual(statements["TellTheAlarmTopic"]["actions"], ["sns:Publish"])
        self.assertEqual((statements["ValidateThePlansPolicies"]["actions"], statements["ValidateThePlansPolicies"]["resources"]),
                         (["access-analyzer:ValidatePolicy"], ["*"]))
        # W130: each tunnel's token (the identity task's, the console tunnel the staff task joins), one secret by name
        # each, written and never read back.
        secret = statements["KeepTheTunnelSecrets"]
        self.assertEqual(secret["resources"],
                         [f"arn:aws:secretsmanager:${{local.region}}:${{local.account}}:secret:${{local.contract.{plane}.tunnel_secret}}-*"
                          for plane in ("identity", "staff")])
        self.assertNotIn("secretsmanager:GetSecretValue", secret["actions"])
        self.assertTrue(all(action.startswith("secretsmanager:") and "*" not in action for action in secret["actions"]))
        # W135: the source slots the Workers deploy mints, made and put, never read back (the ceiling's NoWorkloadData).
        minted = statements["MintTheSlotsItSets"]
        self.assertEqual(sorted(minted["actions"]), ["secretsmanager:DescribeSecret", "secretsmanager:PutSecretValue"])
        self.assertEqual(minted["resources"], "${local.minted_slots}")
        # W130c: the one value it reads, the console's Access client, the very slot the ceiling excepts.
        access = statements["ReadTheAccessClient"]
        self.assertEqual(access["actions"], ["secretsmanager:GetSecretValue"])
        self.assertEqual(access["resources"], ceiling()["NoWorkloadData"]["not_resources"][1:])
        # W130c: the identity provider's mail domain, this one SES identity only.
        mail = statements["KeepTheMailDomain"]
        self.assertEqual(mail["resources"], ["arn:aws:ses:${local.region}:${local.account}:identity/${local.contract.identity.smtp.domain}"])
        self.assertTrue(all(action.startswith("ses:") and "*" not in action and "Send" not in action for action in mail["actions"]))
        self.assertEqual(set(statements), {"EncryptTheEdgeStacksState", "AskTheVendorForTheSmokesReadGrant", "TellTheAlarmTopic",
                                           "KeepTheTunnelSecrets", "ValidateThePlansPolicies", "MintTheSlotsItSets",
                                           "ReadTheAccessClient", "KeepTheMailDomain"})

    def test_every_aws_cli_call_of_the_front_door_s_provisioners_is_in_its_apply_policy(self) -> None:
        """W119: the photo path's invalidation (infra/cdn/photos.tf) runs the AWS CLI inside the apply; a call the
        role may not make would fail that apply after the distribution has already moved."""
        policy = json.loads((PLATFORM / ci()["cloudflare"]["apply_policy"]).read_text(encoding="utf-8"))
        granted = {action for statement in policy["Statement"] if statement["Effect"] == "Allow"
                   for action in ([statement["Action"]] if isinstance(statement["Action"], str) else statement["Action"])}
        camel = lambda words: "".join(word.capitalize() for word in words.split("-"))  # noqa: E731
        needed = set()
        for named in aws_stack.stack(PLATFORM / "infra" / "cdn")["resource"].values():
            for block in named.values():
                for run in block.get("provisioner", {}).get("local-exec", []):
                    for service, waiter, operation in re.findall(r"\baws ([a-z0-9-]+) (?:wait ([a-z-]+)|([a-z-]+))", run["command"]):
                        # A waiter polls the noun's get-call: `wait invalidation-completed` is GetInvalidation.
                        needed.add(f"{service}:Get{camel(waiter.rpartition('-')[0])}" if waiter else f"{service}:{camel(operation)}")
        self.assertEqual(needed, {"cloudfront:CreateInvalidation", "cloudfront:GetInvalidation"})
        self.assertEqual(needed - granted, set(), "the apply role cannot make these calls")
        invalidation = aws_stack.stack(PLATFORM / "infra" / "cdn")["resource"]["terraform_data"]["photo_invalidation"]
        [run] = invalidation["provisioner"]["local-exec"]
        self.assertEqual((invalidation["triggers_replace"]["path"], run["environment"]["PATTERN"]),
                         ("${local.photo_path_pattern}",) * 2, "it invalidates the photo behaviour's own path")

    def test_the_alarm_role_only_tells_the_alarm_topic_and_reads_read_only_access(self) -> None:
        [tell, read] = body("data.aws_iam_policy_document.alarm", CI_STACK)["statement"]
        self.assertEqual((tell["actions"], tell["resources"]), (["sns:Publish"], ["${local.alarm_topic}"]))
        self.assertEqual((read["actions"], read["resources"]),
                         (["iam:GetPolicy", "iam:GetPolicyVersion"], ["${local.ci.read_only.policy}"]))

    def test_the_state_key_rotates_and_both_ci_roles_can_read_it_to_plan(self) -> None:
        key = body("aws_kms_key.edge_state", ROOT_STACK)
        self.assertTrue(key["enable_key_rotation"])
        # AWS's default statement only (the account's IAM decides): the front door's IAM user that re-keyed the states
        # has no statement since the apply moved to CI (root ADR-0637).
        self.assertEqual(key["policy"], "${data.aws_iam_policy_document.edge_state_key.json}")
        policy = body("data.aws_iam_policy_document.edge_state_key", ROOT_STACK)
        [root] = policy["statement"]
        self.assertEqual((root["actions"], root["principals"]),
                         (["kms:*"], [{"type": "AWS", "identifiers": ["arn:aws:iam::${local.account}:root"]}]))
        self.assertNotIn("dynamic", policy)
        self.assertNotIn("temporary_key_users", ci()["cloudflare"])


class TheCheckRole(unittest.TestCase):
    """Root ADR-0648: the production checks' role, which main of the private operations repository assumes, can ever
    only start the check launcher and read its runs and the check's log (infra/aws-ci-root check.tf). That repository has no environment and no branch rule on GitHub Free, so this is held by the fixed
    layer, never by a merged change of infra/aws-ci."""

    def test_it_trusts_a_run_of_main_of_the_operations_repository_and_nothing_else(self) -> None:
        check, owner = ci()["check"], IDENTITY["owner"]
        values = EachRoleTrustsOneSubject.trust(self, "data.aws_iam_policy_document.check_trust")
        self.assertEqual(values, [f"repo:{owner['login']}@{owner['id']}/perfectory-ops@1421644466:ref:refs/heads/main"])
        # The same organization as this repository, by its id (the subject is the immutable one, as this repository's).
        self.assertEqual(check["repository"]["full_name"], f"{owner['login']}/{check['repository']['name']}")
        role = body("aws_iam_role.check", ROOT_STACK)
        self.assertEqual((role["name"], role["path"], role["assume_role_policy"]),
                         ("${local.ci.check.role}", "${local.ci.path}", "${data.aws_iam_policy_document.check_trust.json}"))

    def test_its_guard_holds_it_to_starting_the_launcher_and_reading_the_result(self) -> None:
        guard = statements("data.aws_iam_policy_document.check_guard", ROOT_STACK)
        account, region, check = contract()["account"]["id"], contract()["region"], ci()["check"]
        self.assertEqual({sid: each["effect"] for sid, each in guard.items()}, dict.fromkeys(guard, "Deny"))
        only = guard["OnlyStartACheckAndReadItsResult"]
        self.assertEqual(only["resources"], ["*"])
        # Reads, and starting the launcher. Never RunTask: its caller may override a container's command, environment
        # and roles, and IAM has no condition on an override (the launcher puts in only a declared check's name and
        # arguments), nor PassRole.
        self.assertEqual([action for action in only["not_actions"] if not READ_VERB.match(action)], ["states:StartExecution"])
        for refused in ("ecs:RunTask", "ecs:StartTask", "iam:PassRole", "states:StartSyncExecution", "states:UpdateStateMachine"):
            self.assertFalse(any(fnmatch.fnmatchcase(refused, action) for action in only["not_actions"]), refused)
        self.assertEqual(arns(guard["OnlyTheCheckLauncher"]["not_resources"], ROOT_STACK),
                         [f"arn:aws:states:{region}:{account}:stateMachine:{check['launcher']}"])
        self.assertEqual(arns(guard["OnlyItsRuns"]["not_resources"], ROOT_STACK),
                         [f"arn:aws:states:{region}:{account}:execution:{check['launcher']}:*"])
        self.assertEqual(arns(guard["OnlyTheChecksLog"]["not_resources"], ROOT_STACK),
                         [f"arn:aws:logs:{region}:{account}:log-group:{check['task']['log_group']}:log-stream:*"])
        # The guard stays on: this layer's policy on this layer's attachment, which the IAM pipeline role never detaches.
        policy = body("aws_iam_policy.check_guard", ROOT_STACK)
        self.assertEqual((policy["path"], policy["policy"]), ("${local.ci.root.path}", "${data.aws_iam_policy_document.check_guard.json}"))
        attached = body("aws_iam_role_policy_attachment.check_guard", ROOT_STACK)
        self.assertEqual((attached["role"], attached["policy_arn"]), ("${aws_iam_role.check.name}", "${aws_iam_policy.check_guard.arn}"))
        # The launcher and the task's roles are under the managed names, the only ones the apply role may make.
        for name in (check["launcher"], check["task"]["role"], check["task"]["execution_role"]):
            self.assertTrue(any(name.startswith(f"{prefix}-") for prefix in ci()["managed_names"]), name)


if __name__ == "__main__":
    unittest.main()

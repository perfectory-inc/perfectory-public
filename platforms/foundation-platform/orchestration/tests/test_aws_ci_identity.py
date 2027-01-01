"""The CI identity of the AWS platform account (infra/aws-ci and its fixed layer infra/aws-ci-root)
against the stacks it applies.

infra/aws-ci, infra/aws-ci-root and the stacks the contract's `ci.stacks` names, as the parser reads them (aws_stack.py):

- the fixed layer: what it makes, as names, and that infra/aws-ci makes nothing but IAM roles' policies. Who its roles
  are and trust, and what its policies refuse and leave open, is its own test's (infra/aws-ci-root/tests), which
  reads the policies as AWS is sent them;
- each environment a role trusts is one tools/github/environments.json lets only main deploy to;
- the contract's lists of the calls that return a workload's data name every one, but the two a refresh needs, each a
  value its state holds too: the state objects and the stacks' SSM parameters, under the managed names;
- the SSM calls are the parameters' reads and writes alone (no shell: SendCommand, StartSession), and the keys
  the apply role makes carry the project's tag, are kept only while they do and are used only by their own
  policy: no IAM statement grants a key's cryptography; this stack's own key is never the apply role's;
- every type a ci stack declares has its service in the plan role's reads and, for a resource, in the apply
  role's writes, so a new kind of resource cannot reach main before the role can apply it
  (the class the 2026-11-24 drift cases named, code needing what its definition does not grant);
- every role a ci stack makes is named within the contract's managed names, the only ones the apply role may
  create or change, carries the workload boundary, and is assumed only by an AWS service (a trust that lets an
  account or a person in shows in review as this test failing); the apply role writes only the ci stacks'
  states, never this stack's, never the state bucket's settings and never the CI identity; neither it nor a
  bounded role may open a resource to another principal; no stack makes a user or a key;
- the contract lists every variable a ci stack declares without a default (the apply gives each one listed);
- the workflows assume the contract's roles: the plan role in ci.yml's infra-plan job on a worker branch, and each
  stack's own in aws-apply.yml's one job, which release.yml calls for every stack in the contract's environment;
- the Lakekeeper canary: its job plans prod with the apply role, and only when prod changes reads its
  one secret with the canary role, which main's environment alone may assume and which reads that slot and nothing
  else, while the slot lets no one else read it; prod applies after the canary.
"""

from __future__ import annotations

import fnmatch
import importlib.util
import json
import pathlib
import re
import sys
import unittest

import aws_stack
from aws_stack import body, statements

sys.path.insert(0, str(aws_stack.ROOT / "scripts" / "deploy"))
import images  # noqa: E402

PLATFORM = aws_stack.PLATFORM
ROOT = aws_stack.ROOT
CI_STACK = PLATFORM / "infra" / "aws-ci"
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
IDENTITY = json.loads((ROOT / "tools" / "github" / "repository-identity.json").read_text(encoding="utf-8"))
ENVIRONMENTS = json.loads((ROOT / "tools" / "github" / "environments.json").read_text(encoding="utf-8"))

# The IAM service of each provider type family, longest prefix first. A type no prefix covers fails the test
# below: map it here and grant its service to the roles in infra/aws-ci.
SERVICES = {
    "aws_api_gateway_": "apigateway",
    "aws_appautoscaling_": "application-autoscaling",
    "aws_autoscaling_": "autoscaling",
    "aws_accessanalyzer_": "access-analyzer",
    "aws_ami": "ec2",
    "aws_backup_": "backup",
    "aws_budgets_": "budgets",
    "aws_chatbot_": "chatbot",
    "aws_ecr_": "ecr",
    "aws_cloudwatch_event_": "events",
    "aws_cloudwatch_log_": "logs",
    "aws_cloudwatch_metric_alarm": "cloudwatch",
    "aws_ce_": "ce",
    "aws_codebuild_": "codebuild",
    "aws_codeconnections_": "codeconnections",
    "aws_cloudtrail": "cloudtrail",
    "aws_cognito_": "cognito-idp",
    "aws_computeoptimizer_": "compute-optimizer",
    "aws_db_": "rds", "aws_dynamodb_": "dynamodb",
    "aws_default_security_group": "ec2",
    "aws_ec2_instance_type": "ec2",
    "aws_ecs_": "ecs",
    "aws_eip": "ec2",
    "aws_iam_policy_document": None,
    "aws_iam_": "iam",
    "aws_instance": "ec2",
    "aws_internet_gateway": "ec2",
    "aws_egress_only_internet_gateway": "ec2",
    "aws_kms_": "kms",
    "aws_lambda_": "lambda",
    "aws_launch_template": "ec2",
    "aws_nat_gateway": "ec2",
    "aws_route": "ec2",
    "aws_route_table": "ec2",
    "aws_s3_": "s3",
    "aws_scheduler_": "scheduler",
    "aws_secretsmanager_": "secretsmanager",
    "aws_security_group": "ec2",
    "aws_service_discovery_": "servicediscovery",
    "aws_sfn_": "states",
    "aws_ses_": "ses",
    "aws_sns_": "sns",
    "aws_sqs_": "sqs",
    "aws_ssm_": "ssm",
    "aws_subnet": "ec2",
    "aws_vpc": "ec2",
}
# The services a role of the stacks may be assumed by (each role's assume_role_policy).
TRUSTED_SERVICES = {"apigateway.amazonaws.com", "backup.amazonaws.com", "chatbot.amazonaws.com", "ec2.amazonaws.com", "ecs-tasks.amazonaws.com", "events.amazonaws.com",
                    "lambda.amazonaws.com", "monitoring.rds.amazonaws.com", "restore-testing.backup.amazonaws.com", "scheduler.amazonaws.com",
                    "ses.amazonaws.com", "states.amazonaws.com"}
# Calls that return a workload's data or run inside it: no plan action may match one.
DATA_CALLS = [
    "secretsmanager:GetSecretValue", "secretsmanager:BatchGetSecretValue", "logs:GetLogEvents", "logs:FilterLogEvents",
    "logs:StartQuery", "logs:GetQueryResults", "logs:StartLiveTail", "logs:GetLogRecord", "lambda:InvokeFunction",
    "ecs:ExecuteCommand", "s3:GetObject", "ssm:GetParameter", "kms:Decrypt", "ec2:GetPasswordData",
]
# IAM access level Read: a describe, get, list or view, and Access Analyzer's ValidatePolicy, which takes a document and
# reads nothing of the account (scripts/deploy/aws-stack.py invalid, W131).
# IAM's Read access level by its verbs (codebuild:BatchGetProjects is how a refresh reads a project).
READ_VERB = re.compile(r"^([a-z0-9-]+:(BatchGet|Describe|Get|List|View)|access-analyzer:ValidatePolicy$)")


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
            node = aws_stack.of_a_contract(local, stack_dir)
        # A local that only names a part of another (`says = local.contract.says`).
        named = re.fullmatch(r"\$\{(local(?:\.\w+)+)\}", local) if node is None and isinstance(local, str) else None
        if named:
            return value(".".join([named[1], *path[2:]]))
        if node is None:
            if not isinstance(local, str) or len(path) > 2:
                raise AssertionError(f"cannot resolve `{expression}` in {stack_dir.name}")
            return resolve(local, stack_dir, environment)
        for key in path[2:]:
            name, _, index = key.partition("[")
            node = node[name][int(index[:-1])] if index else node[name]
        return str(node)

    return re.sub(r"\$\{([^}]+)\}", lambda match: value(match.group(1)), text)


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
        if attachment["role"] in (f"${{local.ci.{role}.role}}", f"${{local.ci.deployers.roles.{role}.role}}"):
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


def deployer(stack: dict) -> str:
    """The CI role that applies a stack: its deployer's, or the apply role."""
    return stack.get("deployer", "apply")


def role_allowed(role: str) -> list[str]:
    return [action for statement in role_statements(role).values() if statement.get("effect", "Allow") == "Allow"
            for action in statement.get("actions", [])]


def service_of(type_: str) -> str | None:
    for prefix in sorted(SERVICES, key=len, reverse=True):
        if type_.startswith(prefix):
            return SERVICES[prefix]
    raise AssertionError(f"{type_}: no IAM service is mapped; map it in SERVICES and grant it in infra/aws-ci")


def workload_boundary() -> str:
    return f"arn:aws:iam::{contract()['account']['id']}:policy{ci()['path']}{ci()['boundary']}"


class TheFixedLayer(unittest.TestCase):
    """What CI can grant itself is the ceiling, which only the SSO profile changes; infra/aws-ci holds only what the
    roles may do."""

    def test_what_the_layer_makes_is_what_its_own_test_asks_about(self) -> None:
        # Its test (tests/fixed_layer.tftest.hcl) asks by name who each role is, what it carries and what is refused of
        # each thing here. A new one is written here once that test asks about it too: who may change it, use it, open it.
        made = aws_stack.stack(ROOT_STACK)["resource"]
        self.assertEqual({kind: set(blocks) for kind, blocks in made.items()}, {
            "aws_cloudtrail": {"management"},
            "aws_cloudwatch_log_group": {"check_runner"},
            "aws_codebuild_project": {"check_runner"},
            "aws_codebuild_webhook": {"check_runner"},
            "aws_codeconnections_connection": {"check_runner"},
            "aws_glue_catalog_database": {"tables"},
            "aws_iam_openid_connect_provider": {"github"},
            "aws_iam_outbound_web_identity_federation": {"account"},
            "aws_iam_policy": {"ai_node", "ai_node_guard", "ceiling", "check_guard", "check_runner", "deployer_guard", "iam", "reads", "records_lift", "say", "workload_boundary"},
            "aws_iam_role": {"ai_node", "alarm", "apply", "audit", "canary", "check", "check_runner", "cloudflare", "deployer", "iam", "images", "plan", "records_lift", "say"},
            "aws_iam_role_policy_attachment": {"ai_node", "ai_node_guard", "check_guard", "check_runner", "deployer_guard", "iam", "reads", "records_lift", "say"},
            "aws_kms_alias": {"edge_state", "mail_state", "sso_secrets_state"},
            "aws_kms_key": {"edge_state", "mail_state"},
            "aws_s3_bucket": {"kept_static", "member_papers", "said", "tables", "trail"},
            "aws_s3_bucket_lifecycle_configuration": {"kept_static", "said", "tables", "trail"},
            "aws_s3_bucket_object_lock_configuration": {"said"},
            "aws_s3_bucket_ownership_controls": {"trail"},
            "aws_s3_bucket_policy": {"kept_static", "member_keys_guard", "said", "tls_only", "trail"},
            "aws_s3_bucket_public_access_block": {"kept_static", "member_papers", "said", "tables", "trail"},
            "aws_s3_bucket_server_side_encryption_configuration": {"trail"},
            "aws_s3_bucket_versioning": {"said", "tables", "trail"},
            "aws_secretsmanager_secret": {"canary_r2"},
            "aws_secretsmanager_secret_policy": {"canary_r2"},
            "aws_ssm_document": {"ai_node_converge"},
        })
        # What a plan never shows: a bucket kept from a destroy, and a runner that waits for GitHub to accept the
        # connection. Never a precondition on it: one failed every plan of the layer while it was PENDING (12-15).
        for kept in (made["aws_s3_bucket"]["trail"], made["aws_s3_bucket"]["tables"], made["aws_s3_bucket"]["said"], made["aws_glue_catalog_database"]["tables"]):
            self.assertEqual(kept["lifecycle"], [{"prevent_destroy": True}])
        for kind in ("aws_codebuild_project", "aws_codebuild_webhook"):
            self.assertEqual(made[kind]["check_runner"]["count"], "${local.runner_connected ? 1 : 0}")
        self.assertNotIn("lifecycle", made["aws_codebuild_project"]["check_runner"])

    def test_infra_aws_ci_holds_only_what_the_roles_may_do(self) -> None:
        # So the IAM pipeline role, which writes those policies alone, applies all of it; a role (who may assume it),
        # a key, a secret or anything with a resource policy is the fixed layer's (the 2026-12-05 review).
        self.assertLessEqual(set(aws_stack.stack(CI_STACK)["resource"]), {"aws_iam_policy", "aws_iam_role_policy", "aws_iam_role_policy_attachment"})
        names = {f"${{local.ci.{role}.role}}" for role in ("plan", "apply", "audit", "check", "images")} | {f"${{local.{role}.role}}" for role in ("cloudflare", "alarm", "canary")}
        names |= {f"${{local.ci.deployers.roles.{role}.role}}" for role in ci()["deployers"]["roles"]}
        for address, block in aws_stack.blocks(CI_STACK):
            if address.startswith("aws_iam_role_policy."):
                self.assertIn(block["role"], names, address)
            elif address.startswith("aws_iam_role_policy_attachment."):
                # One attachment per entry of local.ci_attachments, held below.
                self.assertEqual((address, block["for_each"], block["role"]), ("aws_iam_role_policy_attachment.ci", "${local.ci_attachments}", "${each.value.role}"))
        for address, attachment in body("local.ci_attachments", CI_STACK).items():
            self.assertIn(attachment["role"], names, address)


class TheEnvironmentsTheRolesTrust(unittest.TestCase):

    def test_only_main_deploys_to_those_environments(self) -> None:
        self.assertNotEqual(ci()["iam"]["environment"], ci()["environment"], "the apply jobs' token would assume it")
        for name in (ci()["environment"], ci()["iam"]["environment"]):
            environment = ENVIRONMENTS[name]
            settings = environment["settings"]
            self.assertEqual(settings["deployment_branch_policy"], {"protected_branches": False, "custom_branch_policies": True}, name)
            self.assertEqual(environment["branch_policies"], [{"name": "main", "type": "branch"}], name)
            self.assertFalse(settings["can_admins_bypass"], name)
            # No reviewer and no wait: the merge queue is the approval.
            self.assertEqual((settings["reviewers"], settings["wait_timer"]), ([], 0), name)


class TheReadsUnderReadOnlyAccess(unittest.TestCase):
    """What the plan and apply roles read is the fixed layer's (infra/aws-ci-root reads.tf, coordinator 2026-12-09,
    W133): AWS's ReadOnlyAccess, so a new resource type never breaks every plan for want of a hand-listed read, under a
    floor that refuses a workload's data. The plan role holds nothing of infra/aws-ci."""

    def test_the_plan_role_holds_nothing_of_infra_aws_ci(self) -> None:
        self.assertEqual(role_documents("plan"), [])

    def test_every_call_beyond_read_only_access_is_a_read(self) -> None:
        self.assertEqual([action for action in ci()["read_only"]["beyond"] if not READ_VERB.match(action)], [])

    def test_the_contract_names_every_data_call_but_what_a_refresh_reads(self) -> None:
        # A refresh makes two data calls, each returning what the states hold: the state objects, and an SSM parameter's
        # value, which the provider reads decrypted (6.72.0 internal/service/ssm/parameter.go), under the managed names only.
        read_only = ci()["read_only"]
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
             # The AI node's registration and association (TheAiNode): reads, and the apply role's writes.
             "ssm:DescribeActivations", "ssm:DescribeAssociation", "ssm:DescribeDocument",
             # A refresh of that document reads its content and sharing too (the plan role).
             "ssm:DescribeDocumentPermission", "ssm:GetDocument",
             "ssm:CreateActivation", "ssm:DeleteActivation", "ssm:CreateAssociation", "ssm:DeleteAssociation",
             "ssm:UpdateAssociation"}
# A key's cryptography: who may do these is the key's own policy, never the CI roles' IAM.
KEY_CRYPTOGRAPHY = ["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey", "kms:GenerateDataKeyWithoutPlaintext",
                    "kms:ReEncryptFrom", "kms:ReEncryptTo", "kms:CreateGrant"]
# What a key's one role may do with it when it calls KMS itself, by the key's usage: a signing key's (sigstore
# pkg/signature/kms/aws v1.10.8 client.go: the audit witness), a contact's sealing key and a phone's
# HMAC key (the member service).
DIRECT_USE = {
    "SIGN_VERIFY": {"kms:DescribeKey", "kms:GetPublicKey", "kms:Sign"},
    # GenerateDataKey: envelope encryption, a data key made and wrapped (the member contacts' keys).
    "ENCRYPT_DECRYPT": {"kms:Encrypt", "kms:Decrypt", "kms:GenerateDataKey"},
    "GENERATE_VERIFY_MAC": {"kms:GenerateMac"},
}


# The services the apply role holds whole (`<service>:*`), each in the account's Region only: the stacks own every
# resource of theirs there (apigateway on its HTTP APIs only: IAM's validation lacks its tag action). Any other grant
# names its actions: the W128 L3 review (2026-12-04) found autoscaling:* and RunInstances on '*' (the NAT instance).
WHOLE_SERVICES = {"apigateway", "chatbot", "cognito-idp", "ecs", "events", "lambda", "rds", "secretsmanager", "servicediscovery", "sns"}


class TheNatInstanceIsHeldToTheProject(unittest.TestCase):
    def test_no_other_service_is_granted_whole(self) -> None:
        whole = {action.split(":")[0] for role in ("apply", "base") for action in role_allowed(role) if re.fullmatch(r"[a-z0-9-]+:\*", action)}
        self.assertLessEqual(whole, WHOLE_SERVICES)
        for statement in (*role_statements("apply").values(), *role_statements("base").values()):
            if statement.get("effect", "Allow") == "Allow" and any(action.split(":")[0] in WHOLE_SERVICES and action.endswith(":*")
                                                                    for action in statement.get("actions", [])):
                # Each in one Region: the account's, or the alarm channel's control Region for chatbot.
                regions = [condition for condition in statement["condition"] if condition["variable"] == "aws:RequestedRegion"]
                self.assertEqual([condition["test"] for condition in regions], ["StringEquals"], statement.get("sid"))

    def test_the_alarm_channel_s_tags_are_set_by_its_name_in_any_region(self) -> None:
        """The base's default tags reach the channel, and its tag calls do not match the Region its other calls are held to."""
        statement = role_statements("base")["TagTheAlarmChannel"]
        self.assertEqual(statement["actions"], ["chatbot:TagResource", "chatbot:UntagResource"])
        self.assertTrue(statement["resources"][0].endswith("chat-configuration/slack-channel/${local.contract.alarms.chatbot.configuration_name}"))
        self.assertNotIn("condition", statement)

    def test_no_instance_is_stopped_or_terminated_and_every_launch_is_from_the_project_s_template(self) -> None:
        base, apply = role_statements("base"), role_statements("apply")
        # The NAT is the base's: no other deploy role launches an instance or changes the group.
        self.assertFalse(set(statements("data.aws_iam_policy_document.apply_nat", CI_STACK)) & set(apply))
        for sid, statement in {**apply, **base}.items():
            if statement.get("effect", "Allow") != "Allow":
                continue
            for call in ("ec2:TerminateInstances", "ec2:StopInstances", "ec2:RebootInstances", "ec2:ModifyInstanceAttribute"):
                self.assertEqual([action for action in statement.get("actions", []) if fnmatch.fnmatchcase(call, action)], [], sid)
            if any(fnmatch.fnmatchcase("ec2:RunInstances", action) for action in statement.get("actions", [])):
                variables = {condition["variable"] for condition in statement.get("condition", [])}
                self.assertTrue(variables & {"ec2:LaunchTemplate", "aws:ResourceTag/project"}, sid)
        self.assertEqual(base["LaunchOnlyFromTheProjectsTemplates"]["resources"], ["arn:aws:ec2:${local.region}:${local.account}:launch-template/*"])
        self.assertEqual(base["KeepTheNatGroup"]["resources"], "${local.managed_autoscaling_groups}")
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
                    if "kms:ViaService" not in conditions:
                        # A key used by its one role directly, no service between: only its usage's own calls.
                        usage = key.get("key_usage", "ENCRYPT_DECRYPT")
                        self.assertLessEqual(set(statement["actions"]), DIRECT_USE[usage], where)
                        self.assertEqual(len(who["values"]), 1, where)
                        continue
                    self.assertEqual(conditions["kms:ViaService"]["test"], "StringEquals", where)


class TheRolesCoverWhatTheStacksDeclare(unittest.TestCase):
    def test_every_type_s_service_is_written_by_the_apply(self) -> None:
        # Reading is ReadOnlyAccess's, every service's (TheReadsUnderReadOnlyAccess).
        for name, stack in ci()["stacks"].items():
            writes = {action.split(":")[0] for action in role_allowed(deployer(stack))}
            parsed = aws_stack.stack(directory(stack))
            for kind in ("resource", "data", "ephemeral"):
                for type_ in parsed[kind]:
                    if not type_.startswith("aws_"):
                        continue
                    service = service_of(type_)
                    if service is None:
                        continue
                    if kind == "resource":
                        self.assertIn(service, writes, f"{name}: resource {type_} writes {service}, which its deploy role does not")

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
        keys = [stack.get("state_key", contract()["state"]["key"]) if "environment" not in stack else lakekeeper(stack["environment"])["state_key"]
                for stack in ci_stacks().values()]
        written = role_statements("apply")["WriteTheStatesCiApplies"]
        self.assertEqual(written["actions"], ["s3:PutObject", "s3:DeleteObject"])
        self.assertEqual(written["resources"], '${[for key in local.ci_state_keys : "${local.state_bucket}/${dirname(key)}/*"]}')
        self.assertIn("local.ci_stacks", body("local.ci_state_keys", CI_STACK))
        self.assertNotIn(ci()["state_key"].split("/")[0], [key.split("/")[0] for key in keys])
        self.assertEqual(len({key.split("/")[0] for key in keys}), len(keys), "two ci stacks share a state directory")

    def test_the_apply_role_never_touches_the_ci_identity_or_lifts_a_boundary(self) -> None:
        apply = role_statements("apply")
        # What else a CI role never does is the ceiling's (infra/aws-ci-root/tests).
        self.assertEqual(set(statements("data.aws_iam_policy_document.apply_guards", CI_STACK)), {"NeverATrustOrAnAssume"})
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

    def test_every_role_of_a_ci_stack_carries_the_boundary(self) -> None:
        boundary = workload_boundary()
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
                     "backup:DeleteBackupVaultLockConfiguration", "backup:UpdateRecoveryPointLifecycle"):
            self.assertEqual([action for action in backups if fnmatch.fnmatchcase(call, action)], [], call)
        # Every copy a plan of the platform's stack makes goes to a vault of the same stack.
        for plan in aws_stack.stack(PLATFORM / "infra" / "aws-base")["resource"].get("aws_backup_plan", {}).values():
            for rule in plan["rule"] if isinstance(plan["rule"], list) else [plan["rule"]]:
                copies = rule.get("copy_action", [])
                for action in copies if isinstance(copies, list) else [copies]:
                    self.assertRegex(action["destination_vault_arn"], r"^\$\{aws_backup_vault\.[a-z_]+\.arn\}$")

    def test_every_permission_to_call_a_function_names_our_own_distributions(self) -> None:
        # The guard holds who calls (CloudFront); IAM has no key for whose distribution, so it is held here.
        for path in sorted((PLATFORM / "infra").glob("*/")):
            if not list(path.glob("*.tf")):
                continue
            for name, permission in aws_stack.stack(path)["resource"].get("aws_lambda_permission", {}).items():
                with self.subTest(stack=path.name, permission=name):
                    self.assertEqual(permission["principal"], "cloudfront.amazonaws.com")
                    self.assertRegex(resolve(permission["source_arn"], path), rf"^arn:aws:cloudfront::{contract()['account']['id']}:distribution/")

    def test_the_apply_role_keeps_the_settings_of_the_stacks_own_buckets_alone(self) -> None:
        apply = role_statements("apply")
        # Bucket settings only on the stacks' own buckets by their names (the audit bucket;
        # the load test's results; W140: the work store; the customer photo copy; the members' data keys; their papers; the customers' mail), never a wildcard that would reach the state bucket's (which the
        # ceiling refuses besides).
        settings_statements = [statement for statement in {**apply, **role_statements("base")}.values() if statement.get("effect", "Allow") == "Allow"
                               and any(action.startswith("s3:PutBucket") for action in statement.get("actions", []))]
        self.assertEqual(sorted(resource for statement in settings_statements for resource in statement["resources"]),
                         ["${local.audit_bucket}", "${local.customer_photo_copy}", "${local.inquiry_bucket}", "${local.load_results_bucket}",
                          "${local.member_keys_bucket}", "${local.member_papers_bucket}", "${local.work_bucket}"],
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
                           lakekeeper(stack["environment"])["state_key"] if "environment" in stack else
                           stack.get("state_key", contract()["state"]["key"]))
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
            for aws in parsed["provider"]["aws"]:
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
        # The IAM stack (applied_by iam) is applied first, by the release's ci job, before every ci stack (ci.iam reason).
        order = [name for name, stack in ci()["stacks"].items() if stack["applied_by"] == "iam"] + list(ci_stacks())
        for name, stack in ci_stacks().items():
            if "after" in stack:
                self.assertLess(order.index(stack["after"]), order.index(name), name)


WORKFLOWS = ROOT / ".github" / "workflows"
CONFIGURE = "aws-actions/configure-aws-credentials@"


def workflow(name: str) -> dict:
    return aws_stack.yaml_file(WORKFLOWS / name)


def aws_role():
    """scripts/ci/aws-role.py, which writes a job's steps.aws outputs from the contract (SSOT item 8)."""
    spec = importlib.util.spec_from_file_location("aws_role", ROOT / "scripts" / "ci" / "aws-role.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def resolved(job: dict, settings: dict) -> dict:
    """A configure-aws-credentials step's settings with each `steps.aws.outputs.<key>` filled in as aws-role.py writes
    it for the keys the job's `aws` step names: what the step assumes on the runner."""
    [step] = [step for step in job["steps"] if step.get("id") == "aws"]
    out = dict(line.split("=", 1) for line in aws_role().outputs(contract(), step["run"].split("aws-role.py", 1)[1].split()))
    expression = re.compile(r"\$\{\{ steps\.aws\.outputs\.(\w+) \}\}")
    return {name: out[match.group(1)] if (match := expression.fullmatch(str(value))) else value
            for name, value in settings.items()}


def assumed(job: dict) -> list[dict]:
    return [resolved(job, step["with"]) for step in job.get("steps", []) if str(step.get("uses", "")).startswith(CONFIGURE)]


def applies() -> dict[str, tuple[str, dict]]:
    """The stacks a release applies: each one's (job id, job), a matrix's job under every stack it names."""
    found = {}
    for job_id, job in workflow("release.yml")["jobs"].items():
        if job.get("uses") == "./.github/workflows/aws-apply.yml":
            named = job["with"]["stack"]
            for stack in job["strategy"]["matrix"]["stack"] if named == "${{ matrix.stack }}" else [named]:
                found[stack] = (job_id, job)
    return found


def role_arn(role: str) -> str:
    named = ci()["deployers"]["roles"].get(role) or ci()[role]
    return f"arn:aws:iam::{contract()['account']['id']}:role{ci()['path']}{named['role']}"


class TheWorkflowsAssumeTheContractsRoles(unittest.TestCase):
    def test_a_job_that_names_its_roles_checks_the_script_out(self) -> None:
        # A sparse checkout lists the files a job reads; one without the script fails its first step
        # (read-only-access 2026-12-16: "can't open file scripts/ci/aws-role.py").
        for path in sorted(WORKFLOWS.glob("*.yml")):
            for name, job in (aws_stack.yaml_file(path).get("jobs") or {}).items():
                steps = job.get("steps") or []
                if not any("aws-role.py" in str(step.get("run", "")) for step in steps):
                    continue
                for step in steps:
                    sparse = (step.get("with") or {}).get("sparse-checkout") if str(step.get("uses", "")).startswith("actions/checkout@") else None
                    if sparse:
                        with self.subTest(workflow=path.name, job=name):
                            self.assertIn("scripts/ci/aws-role.py", str(sparse).split())

    def test_the_plan_job_assumes_the_plan_role_and_nothing_else_does(self) -> None:
        jobs = workflow("ci.yml")["jobs"]
        [plan] = assumed(jobs["infra-plan"])
        self.assertEqual((plan["role-to-assume"], plan["aws-region"]), (role_arn("plan"), contract()["region"]))
        self.assertLessEqual(int(plan["role-duration-seconds"]), ci()["plan"]["session_minutes"] * 60)
        self.assertLess(jobs["infra-plan"]["timeout-minutes"], ci()["plan"]["session_minutes"])
        self.assertEqual([job_id for job_id, job in jobs.items() if job_id != "infra-plan" and assumed(job)], [])

    def test_the_nightly_read_only_access_check_and_its_alert_assume_the_alarm_role(self) -> None:
        # Its own scheduled workflow, not ci.yml, whose terminal job gates a change (W133).
        jobs = workflow("read-only-access.yml")["jobs"]
        alarm = role_arn("alarm")
        for job_id in ("check", "alert"):
            self.assertEqual([step["role-to-assume"] for step in assumed(jobs[job_id])], [alarm])
            self.assertEqual(jobs[job_id]["environment"], "ci-alarm")
        self.assertEqual([job_id for job_id, job in jobs.items() if job_id not in ("check", "alert") and assumed(job)], [])

    def test_a_release_applies_every_stack_in_the_environment_its_role_trusts(self) -> None:
        fronts = {name: ci()["cloudflare"]["environment"] for name in ci()["cloudflare"]["stacks"]}
        applied = {name: ci()["deployers"]["roles"][stack["deployer"]]["environment"] if "deployer" in stack else ci()["environment"]
                   for name, stack in ci_stacks().items()}
        own = {"ci": ci()["iam"]["environment"], "ci-root": ci()["iam"]["environment"]}
        self.assertEqual({name: job["with"]["environment"] for name, (_, job) in applies().items()}, fronts | applied | own)

    def test_the_one_job_assumes_the_stack_s_role_for_as_long_as_its_session(self) -> None:
        for stack, role in {**{name: role_arn(deployer(stack)) for name, stack in ci_stacks().items()},
                            **{name: role_arn("cloudflare") for name in ci()["cloudflare"]["stacks"]},
                            "ci": iam_role_arn(), "ci-root": iam_role_arn()}.items():
            named = dict(line.split("=", 1) for line in aws_role().of_stack(contract(), stack))
            self.assertEqual((named["role"], named["region"]), (role, contract()["region"]), stack)
            self.assertLess(int(named["minutes"]) * 60, int(named["seconds"]), stack)
        named = dict(line.split("=", 1) for line in aws_role().of_stack(contract(), "platform"))
        self.assertEqual(int(named["seconds"]), ci()["apply"]["session_minutes"] * 60)
        called = workflow("aws-apply.yml")
        self.assertEqual(called["concurrency"], {"group": "aws-apply-${{ inputs.stack }}", "cancel-in-progress": False})
        [(_, job)] = called["jobs"].items()
        self.assertEqual(job["environment"], "${{ inputs.environment }}")
        steps = {step.get("name"): step for step in job["steps"]}
        self.assertEqual(steps["Name the stack's role from the platform contract"]["run"], 'python3 scripts/ci/aws-role.py --stack "$STACK"')
        self.assertEqual(steps["Assume the stack's role"]["with"]["role-to-assume"], "${{ steps.aws.outputs.role }}")
        self.assertEqual(steps["Assume the stack's role"]["with"]["role-duration-seconds"], "${{ steps.aws.outputs.seconds }}")
        self.assertEqual(steps["Plan and apply"]["timeout-minutes"], "${{ fromJSON(steps.aws.outputs.minutes) }}")
        # The release's own commit, with main's history the state's record is compared in.
        self.assertEqual(job["steps"][0]["with"], {"persist-credentials": False, "fetch-depth": 0, "filter": "blob:none"})

    def test_what_a_release_changes_it_changes_only_while_it_is_the_newest(self) -> None:
        # GitHub keeps an old run's button. 2026-12-21: one pressed again put identity back on a five-connection pool.
        [(_, one)] = workflow("aws-apply.yml")["jobs"].items()
        jobs = workflow("release.yml")["jobs"]
        for name, job in {"apply": one, "workers": jobs["workers"], "ci-rollback": jobs["ci-rollback"]}.items():
            runs = [str(step.get("run", "")) for step in job["steps"]]
            [asked] = [at for at, each in enumerate(runs) if "aws-stack.py current" in each]
            [assumes] = [at for at, step in enumerate(job["steps"]) if str(step.get("uses", "")).startswith(CONFIGURE)]
            self.assertLess(asked, assumes, name)

    def test_a_stack_runs_after_the_one_it_names(self) -> None:
        for name, stack in ci_stacks().items():
            if "after" in stack:
                self.assertIn(applies()[stack["after"]][0], applies()[name][1]["needs"], name)

    def test_every_stack_waits_for_what_it_stands_on_and_goes_only_when_that_was_applied(self) -> None:
        # The images and their walks, then the CI's permissions, so a stack that needs a new grant gets it in the same run.
        jobs = workflow("release.yml")["jobs"]
        before = {"plan", "images", "flow", "ci", "ci-check", "ci-rollback", "ci-root"}
        for job_id, job in jobs.items():
            if job_id in before:
                continue
            ancestors, queue = set(), list(job["needs"])
            while queue:
                need = queue.pop()
                if need not in ancestors:
                    ancestors.add(need)
                    queue.extend(jobs[need].get("needs", []))
            self.assertLessEqual({"plan", "images", "flow", "ci"}, ancestors, job_id)
            # A build that had nothing to do is skipped, and a skipped job skips all after it, unless their `if` asks for a
            # status itself. Then it has to ask for each job it needs.
            self.assertIn("!cancelled()", job["if"], job_id)
            for need in job["needs"]:
                may_skip = need in ("images", "flow", "workers")
                wanted = f"contains(fromJSON('[\"success\", \"skipped\"]'), needs.{need}.result)" if may_skip else f"needs.{need}.result == 'success'"
                self.assertIn(wanted, job["if"], job_id)
        self.assertEqual(jobs["front"]["needs"], ["platform"])


def iam_role_arn() -> str:
    return f"arn:aws:iam::{contract()['account']['id']}:role{ci()['root']['path']}{ci()['iam']['role']}"


class TheCiPipelineJobs(unittest.TestCase):
    """the jobs of the IAM pipeline's environment run infra/aws-ci and the fixed layer's plan alone (no
    other stack's third-party providers hold a token that role trusts); the self-check runs in main's apply environment
    as the plan role, and its failure rolls the CI's permissions back in a fresh job."""

    def jobs(self) -> dict:
        return workflow("release.yml")["jobs"]

    def runs(self, job: dict) -> str:
        return " ".join(str(step.get("run", "")) for step in job["steps"])

    def test_the_iam_pipeline_s_environment_runs_its_two_stacks_and_their_rollback_alone(self) -> None:
        jobs, environment = self.jobs(), ci()["iam"]["environment"]
        called = {name for name, (_, job) in applies().items() if job["with"]["environment"] == environment}
        self.assertEqual(called, {"ci", "ci-root"})
        self.assertEqual([job_id for job_id, job in jobs.items() if job.get("environment") == environment], ["ci-rollback"])
        job = jobs["ci-rollback"]
        self.assertEqual([step["role-to-assume"] for step in assumed(job)], [iam_role_arn()])
        self.assertLessEqual(int(assumed(job)[0]["role-duration-seconds"]), ci()["iam"]["session_minutes"] * 60)
        self.assertLess(job["timeout-minutes"], ci()["iam"]["session_minutes"])
        calls = [step["run"] for step in job["steps"] if "aws-stack.py" in str(step.get("run", ""))]
        for call in calls:
            self.assertTrue(any(command in call for command in ("aws-stack.py current", "aws-stack.py rollback ci --commit", "aws-stack.py notify ci ")), call)
        # Nothing but this commit's own scripts (the declared artifacts) and that stack: no other stack's providers or modules.
        [(_, one)] = workflow("aws-apply.yml")["jobs"].items()
        for each in (job, one):
            self.assertEqual([step["uses"] for step in each["steps"] if step.get("uses") and not step["uses"].startswith(("actions/checkout@", CONFIGURE))], [])

    def test_the_ci_s_own_permissions_wait_for_no_image(self) -> None:
        # W133, 2026-12-09: the CI's apply, gated on a release's images, was skipped, and an earlier run's rollback stayed
        # applied. They run no image: nothing they need builds one.
        jobs = self.jobs()
        self.assertEqual({name: jobs[name].get("needs", []) for name in ("ci", "ci-check", "ci-rollback", "ci-root")},
                         {"ci": [], "ci-check": ["ci"], "ci-rollback": ["ci", "ci-check"], "ci-root": []})
        for job_id in ("ci", "ci-root"):
            self.assertEqual(jobs[job_id]["if"], "${{ github.ref == 'refs/heads/main' }}", job_id)
        outputs = workflow("aws-apply.yml")["true"]["workflow_call"]["outputs"]
        self.assertEqual({name: output["value"] for name, output in outputs.items()},
                         {"changes": "${{ jobs.apply.outputs.changes }}", "previous": "${{ jobs.apply.outputs.previous }}"})
        # The self-check plans this commit, as a worker branch's plan does.
        self.assertIn("aws-stack.py check-plans", self.runs(jobs["ci-check"]))
        self.assertEqual(jobs["ci-check"]["steps"][0]["with"]["fetch-depth"], 0)

    def test_the_self_check_plans_every_stack_as_the_plan_role_in_main_s_apply_environment(self) -> None:
        job = self.jobs()["ci-check"]
        self.assertEqual(job["environment"], ci()["environment"])
        self.assertEqual(job["needs"], ["ci"])
        self.assertEqual(job["if"], "${{ needs.ci.outputs.changes == 'true' }}")
        self.assertEqual([step["role-to-assume"] for step in assumed(job)], [role_arn("plan")])
        self.assertIn("aws-stack.py check-plans", self.runs(job))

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
        whole = workflow("release.yml")["concurrency"]
        self.assertEqual((whole["group"], whole["cancel-in-progress"]), ("${{ github.workflow }}-${{ github.ref }}", "${{ github.event_name == 'pull_request' }}"))


class TheLakekeeperCanary(unittest.TestCase):
    """the dev rig's canary as a job of main's environment, with one role for its one secret."""

    def test_the_canary_job_plans_prod_then_reads_its_secret_only_when_prod_changes(self) -> None:
        job = workflow("release.yml")["jobs"]["lakekeeper-canary"]
        self.assertEqual(job["environment"], ci()["environment"])
        steps = [step for step in job["steps"] if str(step.get("uses", "")).startswith(CONFIGURE)]
        roles = [resolved(job, step["with"])["role-to-assume"] for step in steps]
        self.assertEqual(roles, [role_arn("apply"), role_arn("canary"), role_arn("apply")])
        canary_role = next(step for step in steps if resolved(job, step["with"])["role-to-assume"] == role_arn("canary"))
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

    def test_prod_applies_after_the_canary(self) -> None:
        self.assertEqual(workflow("release.yml")["jobs"]["lakekeeper-prod"]["needs"], ["lakekeeper-canary"])

    def test_the_canary_role_reads_only_its_slot(self) -> None:
        reads, signs_in, pulls = body("data.aws_iam_policy_document.canary", CI_STACK)["statement"]
        self.assertEqual((reads["actions"], reads["resources"]), (["secretsmanager:GetSecretValue"], ["${local.canary.secret_arn}"]))
        # And it takes the code location's image, whose reconciler it runs, and no other.
        self.assertEqual((signs_in["actions"], signs_in["resources"]), (["ecr:GetAuthorizationToken"], ["*"]))
        self.assertEqual(pulls["actions"], ["ecr:BatchGetImage", "ecr:GetDownloadUrlForLayer"])
        self.assertEqual([resolve(value, CI_STACK) for value in pulls["resources"]],
                         [f"arn:aws:ecr:{contract()['region']}:{contract()['account']['id']}:repository/{ci()['images']['repository_prefix']}code-location"])
        # The slot is the fixed layer's.
        self.assertNotIn("aws_secretsmanager_secret", aws_stack.stack(CI_STACK)["resource"])

    def test_the_slot_s_arn_is_its_name_in_this_account(self) -> None:
        canary = ci()["canary"]
        self.assertTrue(canary["secret_arn"].startswith(
            f"arn:aws:secretsmanager:{contract()['region']}:{contract()['account']['id']}:secret:{canary['secret']}-"))



class TheImagesPusher(unittest.TestCase):
    def test_its_environment_is_one_no_deploy_role_trusts(self) -> None:
        images = ci()["images"]
        self.assertEqual(ENVIRONMENTS[images["environment"]], ENVIRONMENTS[ci()["environment"]])
        deploying = {ci()["environment"], ci()["iam"]["environment"], *(role["environment"] for role in ci()["deployers"]["roles"].values())}
        self.assertNotIn(images["environment"], deploying)

    def test_every_image_an_apply_runs_has_a_repository_and_every_execution_role_may_pull(self) -> None:
        self.assertEqual(ci()["images"]["repositories"], sorted([*images.VARIABLES.values(), *images.SERVICES]))
        for name in ("aws-base", "aws", "aws-lakekeeper"):
            blocks = dict(aws_stack.blocks(PLATFORM / "infra" / name))
            attached = [block for address, block in blocks.items() if address.startswith("aws_iam_role_policy_attachment.")]
            pulls = json.dumps([block for block in attached if block["policy_arn"].endswith("AmazonECSTaskExecutionRolePolicy")
                                or "image_pull" in block["policy_arn"] or "pull_policy" in block["policy_arn"]])
            for role in {re.search(r"aws_iam_role\.\w+", block["execution_role_arn"]).group() for address, block in blocks.items()
                         if address.startswith("aws_ecs_task_definition.")} | ({"aws_iam_role.run_execution"} if name == "aws" else set()):
                with self.subTest(stack=name, role=role):
                    self.assertRegex(pulls, re.escape(role) + r"\b")

    def test_it_pushes_to_the_platform_s_repositories_and_no_other_role_does(self) -> None:
        found = statements("data.aws_iam_policy_document.images", CI_STACK)
        self.assertEqual(found.pop("SignInToTheRegistry")["actions"], ["ecr:GetAuthorizationToken"])
        kept = found.pop("KeepTheWebsStaticFiles")
        self.assertEqual((kept["actions"], kept["resources"]), (["s3:PutObject"], ["${local.kept_static}"]))
        store = contract()["gongzzang_app"]["kept_static"]
        self.assertTrue(store["prefix"].endswith("/") and not store["prefix"].startswith("/"), "the grant ends at a directory")
        [push] = found.values()
        self.assertEqual([resolve(each, CI_STACK) for each in push["resources"]],
                         [f"arn:aws:ecr:{contract()['region']}:{contract()['account']['id']}:repository/perfectory-platform/*"])
        self.assertFalse([action for action in push["actions"] if "Delete" in action or "Policy" in action or "Tag" in action])
        pushing = {address for stack in (ROOT_STACK, CI_STACK) for address, _ in aws_stack.blocks(stack)
                   if address.startswith("data.aws_iam_policy_document.")
                   for statement in statements(address, stack).values() if statement.get("effect", "Allow") == "Allow"
                   for action in statement.get("actions", []) if fnmatch.fnmatchcase("ecr:PutImage", action)}
        # The two boundaries allow everything they do not deny, and grant nothing.
        self.assertEqual(pushing, {f"data.aws_iam_policy_document.{name}" for name in ("ceiling", "workload_boundary", "images")})


class TheEdgeRoles(unittest.TestCase):
    """W123's move off the data host (coordinator 2026-12-02): the Cloudflare deploys' role and the CI-health alarm's
    role, each assumed only by its own environment on main."""

    def test_only_main_deploys_to_each_role_s_environment(self) -> None:
        for key in ("cloudflare", "alarm", "audit"):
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
        # W130: each tunnel's token (the identity task's, the console tunnel the staff task joins, the data API task's),
        # one secret by name each, written and never read back.
        secret = statements["KeepTheTunnelSecrets"]
        self.assertEqual(secret["resources"],
                         [f"arn:aws:secretsmanager:${{local.region}}:${{local.account}}:secret:${{local.contract.{plane}.tunnel_secret}}-*"
                          for plane in ("identity", "staff", "data_api", "member_api", "gongzzang_app")]
                         + [f"arn:aws:secretsmanager:${{local.region}}:${{local.account}}:secret:${{local.contract.{name}}}-*"
                            for name in ("listing_api.edge_secret", "gongzzang_app.load_access_secret")])
        self.assertNotIn("secretsmanager:GetSecretValue", secret["actions"])
        self.assertTrue(all(action.startswith("secretsmanager:") and "*" not in action for action in secret["actions"]))
        # W135: the source slots the Workers deploy mints, made and put, never read back (the ceiling's NoWorkloadData).
        minted = statements["MintTheSlotsItSets"]
        self.assertEqual(sorted(minted["actions"]), ["secretsmanager:DescribeSecret", "secretsmanager:GetResourcePolicy",
                                                  "secretsmanager:ListSecretVersionIds", "secretsmanager:PutSecretValue"])
        self.assertEqual(minted["resources"], "${local.minted_slots}")
        # W130c: the one value it reads, the console's Access client, the very slot the ceiling excepts.
        access = statements["ReadTheAccessClient"]
        self.assertEqual(access["actions"], ["secretsmanager:GetSecretValue"])
        self.assertEqual(access["resources"], ["arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.staff.access.client_secret}-*"])
        # W130c: the identity provider's mail domain and our zones', which the inquiry address is of
        # (the edge stacks apply beside this one, so a domain is granted before a release uses it); these SES identities only.
        mail = statements["KeepTheMailDomain"]
        self.assertEqual(mail["resources"], '${[for domain in local.mail_domains : "arn:aws:ses:${local.region}:${local.account}:identity/${domain}"]}')
        domains = aws_stack.stack(CI_STACK)["locals"]["mail_domains"]
        self.assertEqual(sorted(re.findall(r"local\.contract\.([a-z_.]+)", domains)),
                         ["ci.cloudflare.zones", "identity.smtp.domain"])
        self.assertTrue(all(action.startswith("ses:") and "*" not in action and "Send" not in action for action in mail["actions"]))
        self.assertEqual(set(statements), {"EncryptTheEdgeStacksState", "AskTheVendorForTheSmokesReadGrant", "TellTheAlarmTopic",
                                           "KeepTheTunnelSecrets", "ValidateThePlansPolicies", "MintTheSlotsItSets",
                                           "ReadTheAccessClient", "KeepTheMailDomain", "ReadTheKeyHashes"})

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

    def test_the_alarm_role_only_tells_the_topic_runs_the_edge_probe_and_reads_its_own(self) -> None:
        [tell, run, state, read] = body("data.aws_iam_policy_document.alarm", CI_STACK)["statement"]
        self.assertEqual((tell["actions"], tell["resources"], state["actions"]), (["sns:Publish"], ["${local.alarm_topic}"], ["cloudwatch:DescribeAlarms"]))
        self.assertEqual((run["actions"], run["resources"]), (["lambda:InvokeFunction"], ["arn:aws:lambda:${local.region}:${local.account}:function:${local.contract.tags.project}-edge-probe"]))
        self.assertEqual((read["actions"], read["resources"]), (["iam:GetPolicy", "iam:GetPolicyVersion"], ["${local.ci.read_only.policy}"]))


if __name__ == "__main__":
    unittest.main()

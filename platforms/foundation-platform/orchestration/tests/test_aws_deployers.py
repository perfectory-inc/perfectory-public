"""The deploy roles' guards, request by request (infra/aws-ci-root deployers.tf, contract ci.deployers): what a stack
marks as its own is read-only to every other deploy role, and its secrets, keys and roles serve only the roles it makes."""

from __future__ import annotations

import re
import unittest

import secrets_terraform
from aws_stack import BASE, STACK, blocks, body, contract, stack, statements
from test_aws_ci_ceiling import _matches, normalized, refused
from test_aws_ci_identity import ENVIRONMENTS, ROOT, ROOT_STACK, ci, resolve, subject

ACCOUNT, REGION = contract()["account"]["id"], contract()["region"]
DEPLOYERS = ci()["deployers"]
ROLES = DEPLOYERS["roles"]
TAG = f"aws:ResourceTag/{DEPLOYERS['tag']}"


def roles_of(name: str) -> list[str]:
    return [f"arn:aws:iam::{ACCOUNT}:role{path}*" for path in ROLES[name]["role_paths"]]


def others(guarded: str) -> list[str]:
    return [name for name in ROLES if name != guarded]


def guard(guarded: str) -> list[dict]:
    """The guard of one deploy role, in the evaluator's terms, from its source."""
    document = "data.aws_iam_policy_document.deployer_guard"
    found = statements(document, ROOT_STACK)
    tagged, held = found["AnotherDeployersResourcesAreReadOnly"], found["AnotherDeployersRolesAreReadOnly"]
    assert (tagged["not_actions"], tagged["resources"]) == ("${local.deployer_reads}", ["*"])
    [condition] = tagged["condition"]
    assert condition == {"test": "StringEquals", "variable": "${local.deployer_tag}", "values": "${each.value}"}
    assert held["resources"] == "${flatten([for other in each.value : local.deployer_roles[other]])}"
    rendered = [
        {"Action": None, "NotAction": body("local.deployer_reads", ROOT_STACK), "Resource": ["*"], "NotResource": None,
         "Condition": [("StringEquals", TAG, others(guarded))]},
        {"Action": None, "NotAction": held["not_actions"], "Resource": [role for other in others(guarded) for role in roles_of(other)],
         "NotResource": None, "Condition": []},
    ]
    [made] = body(document, ROOT_STACK)["dynamic"]["statement"]
    [database] = made["content"]
    assert made["for_each"] == '${each.key == "base" ? [] : [true]}', made["for_each"]
    if guarded != "base":
        rendered.append({"Action": database["actions"], "NotAction": None, "Resource": database["resources"], "NotResource": None, "Condition": []})
    return rendered


def boundary() -> list[dict]:
    """The workload boundary's two statements on a deployer's things."""
    found = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)
    used, handed = found["ADeployersSecretsAndKeysAreItsRoles"], found["ADeployersRolesAreHandedOnByItsRoles"]
    made = [role for name in ROLES for role in roles_of(name)]
    for statement in (used, handed):
        assert {"test": "ArnNotLike", "variable": "aws:PrincipalArn", "values": "${flatten(values(local.deployer_roles))}"} in statement["condition"]
    return [
        {"Action": used["actions"], "NotAction": None, "Resource": ["*"], "NotResource": None,
         "Condition": [("StringEquals", TAG, list(ROLES)), ("ArnNotLike", "aws:PrincipalArn", made)]},
        {"Action": handed["actions"], "NotAction": None, "Resource": [f"arn:aws:iam::{ACCOUNT}:role{each['role_paths'][0]}*" for each in ROLES.values()],
         "NotResource": None, "Condition": [("ArnNotLike", "aws:PrincipalArn", made)]},
    ]


def arn(service: str, tail: str) -> str:
    return f"arn:aws:{service}:{'' if service == 'iam' else REGION}:{ACCOUNT}:{tail}"


MEMBER_ROLE = arn("iam", f"role{ROLES['members']['role_paths'][0]}synthetic")
MEMBER_RUN = arn("iam", f"role{ROLES['members']['run_role_path']}synthetic")
LANE_RUN = arn("iam", f"role{contract()['ecs']['run_role_path']}synthetic")
SECRET = arn("secretsmanager", "secret:synthetic-AbCdEf")
DATABASE = arn("rds", "db:synthetic")
OF_MEMBERS, OF_BASE = {TAG: "members"}, {TAG: "base"}


class TheDeployRoles(unittest.TestCase):
    def test_each_is_assumed_by_its_own_environment_on_main_and_the_files_that_apply(self) -> None:
        [statement] = body("data.aws_iam_policy_document.deployer_trust", ROOT_STACK)["statement"]
        self.assertEqual({each["variable"].rpartition(":")[2]: (each["test"], each["values"]) for each in statement["condition"]}, {
            "aud": ("StringEquals", ["${local.ci.oidc.audience}"]),
            "sub": ("StringEquals", ["${local.subject}:environment:${each.value.environment}"]),
            "job_workflow_ref": ("StringEquals", '${[for workflow in local.ci.deployers.workflows : "${local.repository.full_name}/${workflow}@refs/heads/main"]}'),
        })
        # The apply workflow, until release.yml, which the images' pusher trusts too, takes its place.
        self.assertEqual(DEPLOYERS["workflows"][-1], ci()["images"]["workflow"])
        self.assertTrue(any((ROOT / workflow).is_file() for workflow in DEPLOYERS["workflows"]))
        self.assertEqual(resolve("${local.subject}", ROOT_STACK), subject())
        environments = [each["environment"] for each in ROLES.values()]
        self.assertEqual(len({*environments, ci()["environment"], ci()["iam"]["environment"], ci()["images"]["environment"]}), len(ROLES) + 3, "one environment, one role")
        for name in environments:
            self.assertEqual(ENVIRONMENTS[name], ENVIRONMENTS[ci()["environment"]], name)

    def test_their_role_paths_are_managed_names_and_apart(self) -> None:
        paths = [path for each in ROLES.values() for path in each["role_paths"]]
        for path in paths:
            self.assertTrue(any(path.startswith(f"/{name}/") for name in ci()["managed_names"]), path)
            self.assertFalse([other for other in paths if other != path and other.startswith(path)], path)
        # The daemon hands on the run roles by their path: the members' run roles are among them, their services' are not.
        self.assertTrue(ROLES["members"]["run_role_path"].startswith(contract()["ecs"]["run_role_path"]))
        self.assertFalse(ROLES["members"]["role_paths"][0].startswith(contract()["ecs"]["run_role_path"]))
        # The ceiling lets one be made under the workload boundary.
        made = {"aws:PrincipalArn": arn("iam", f"role{ci()['path']}{ROLES['members']['role']}"),
                "iam:PermissionsBoundary": arn("iam", f"policy{ci()['path']}{ci()['boundary']}")}
        self.assertFalse(refused(normalized(), "iam:CreateRole", [MEMBER_ROLE], made))

    def test_every_deploy_role_carries_its_guard(self) -> None:
        self.assertEqual(body("aws_iam_role_policy_attachment.deployer_guard", ROOT_STACK)["for_each"],
                         {"apply": "${aws_iam_role.apply.name}", **{name: f'${{aws_iam_role.deployer["{name}"].name}}' for name in ROLES}})
        self.assertEqual(body("aws_iam_policy.deployer_guard", ROOT_STACK)["path"], "${local.ci.root.path}")

    def test_what_a_stack_marks_is_read_only_to_the_other_deploy_roles(self) -> None:
        writes = [("secretsmanager:PutResourcePolicy", SECRET), ("secretsmanager:PutSecretValue", SECRET), ("secretsmanager:GetSecretValue", SECRET),
                  ("secretsmanager:UntagResource", SECRET), ("kms:PutKeyPolicy", arn("kms", "key/0")), ("kms:UntagResource", arn("kms", "key/0")),
                  ("rds:ModifyDBInstance", DATABASE), ("rds:RemoveTagsFromResource", DATABASE), ("ecs:UpdateService", arn("ecs", "service/a/b")),
                  ("ecs:ExecuteCommand", arn("ecs", "task/a/b")), ("ecs:RunTask", arn("ecs", "task-definition/a:1")),
                  ("lambda:UpdateFunctionCode", arn("lambda", "function:a")), ("ec2:AuthorizeSecurityGroupIngress", arn("ec2", "security-group/a"))]
        for guarded, tag in (("apply", OF_MEMBERS), ("apply", OF_BASE), ("base", OF_MEMBERS), ("members", OF_BASE)):
            for action, resource in writes:
                with self.subTest(guarded=guarded, tag=tag, action=action):
                    self.assertTrue(refused(guard(guarded), action, [resource], tag))
        own = [("apply", {}), ("base", OF_BASE), ("members", OF_MEMBERS), ("base", {}), ("members", {})]
        for guarded, tag in own:
            for action, resource in writes:
                with self.subTest(guarded=guarded, tag=tag, action=action):
                    self.assertFalse(refused(guard(guarded), action, [resource], tag))

    def test_a_plan_still_reads_it_and_a_service_still_stands_on_a_shared_one(self) -> None:
        for action, resource in (("secretsmanager:DescribeSecret", SECRET), ("rds:DescribeDBInstances", DATABASE), ("kms:GetKeyPolicy", arn("kms", "key/0")),
                                 ("elasticloadbalancing:CreateRule", arn("elasticloadbalancing", "listener/app/a/b/c")),
                                 ("servicediscovery:CreateService", arn("servicediscovery", "namespace/a")), ("ec2:CreateSecurityGroup", arn("ec2", "vpc/a")),
                                 ("sns:Publish", arn("sns", "a"))):
            self.assertFalse(refused(guard("apply"), action, [resource], OF_BASE), action)
        # A read of a value or of an object is none of them; a floor of this layer refuses those anywhere.
        reads = body("local.deployer_reads", ROOT_STACK)
        self.assertFalse(_matches("secretsmanager:GetSecretValue", reads, False))
        for action in reads:
            self.assertRegex(action, r"^[a-z0-9-]+:((Describe|Get|List)\*|GetResourcePolicy|Publish|CreateService|CreateSecurityGroup|\*Rule|SetRulePriorities)$")

    def test_a_stacks_roles_are_never_changed_or_handed_on_by_another_deploy_role(self) -> None:
        for guarded in ("apply", "base"):
            for role in (MEMBER_ROLE, MEMBER_RUN):
                for action in ("iam:PassRole", "iam:CreateRole", "iam:PutRolePolicy", "iam:DeleteRole", "sts:AssumeRole"):
                    self.assertTrue(refused(guard(guarded), action, [role], {}), (guarded, action))
                self.assertFalse(refused(guard(guarded), "iam:GetRole", [role], {}), guarded)
        self.assertFalse(refused(guard("members"), "iam:PassRole", [MEMBER_ROLE], {}))
        self.assertFalse(refused(guard("apply"), "iam:PassRole", [LANE_RUN], {}))

    def test_only_the_base_makes_or_restores_a_database(self) -> None:
        for action in ("rds:RestoreDBInstanceFromDBSnapshot", "rds:RestoreDBInstanceToPointInTime", "rds:CreateDBInstance", "rds:CreateDBInstanceReadReplica",
                       "backup:StartRestoreJob"):
            self.assertEqual([refused(guard(name), action, ["*"], {}) for name in ("apply", "members", "base")], [True, True, False], action)
        # What an apply does to a database it holds stays open: a change, and the snapshot before one.
        for action in ("rds:ModifyDBInstance", "rds:CreateDBSnapshot", "rds:DeleteDBSnapshot"):
            self.assertFalse(refused(guard("apply"), action, [DATABASE], {}), action)

    def test_a_deployers_secrets_and_keys_serve_only_the_roles_its_stack_makes(self) -> None:
        for action in ("secretsmanager:GetSecretValue", "kms:Decrypt", "kms:GenerateDataKey"):
            for principal, expected in ((LANE_RUN, True), (arn("iam", "role/perfectory-platform-synthetic"), True), (MEMBER_ROLE, False), (MEMBER_RUN, False)):
                self.assertEqual(refused(boundary(), action, [SECRET], {**OF_MEMBERS, "aws:PrincipalArn": principal}), expected, (action, principal))
            self.assertFalse(refused(boundary(), action, [SECRET], {"aws:PrincipalArn": LANE_RUN}), action)
        daemon = {"aws:PrincipalArn": arn("iam", "role/perfectory-platform-synthetic")}
        self.assertTrue(refused(boundary(), "iam:PassRole", [MEMBER_ROLE], daemon))
        self.assertFalse(refused(boundary(), "iam:PassRole", [MEMBER_RUN], daemon), "the daemon starts the members' runs")


class TheBasesMark(unittest.TestCase):
    """infra/aws-base marks what it makes, but for what another stack changes or reads as well (provider aws.shared)."""

    SHARED = "${aws.shared}"

    def shared(self, kind: str) -> set[str]:
        return {name for name, block in stack(BASE)["resource"][kind].items() if block.get("provider") == self.SHARED}

    def test_the_stack_marks_what_it_makes(self) -> None:
        marked, shared = stack(BASE)["provider"]["aws"]
        self.assertEqual(marked["default_tags"], [{"tags": '${merge(local.contract.tags, { (local.contract.ci.deployers.tag) = "base" })}'}])
        self.assertEqual((shared["alias"], shared["default_tags"]), ("shared", [{"tags": "${local.contract.tags}"}]))

    def test_a_secret_is_marked_when_only_the_bases_own_roles_read_it(self) -> None:
        roles = stack(BASE)["resource"]["aws_iam_role"]
        own = {f"aws-base:{name}" for name, role in roles.items() if role.get("path") == "${local.contract.ci.deployers.roles.base.role_paths[0]}"}
        for secret, (made_by, address) in secrets_terraform.made().items():
            if made_by == "aws-base":
                readers = {reader.partition("[")[0] for reader in contract()["secrets"]["declared"][secret]["readers"]}
                self.assertEqual(address.rpartition(".")[2] in self.shared("aws_secretsmanager_secret"), not readers <= own, secret)

    def test_what_another_stack_changes_or_uses_is_not_marked(self) -> None:
        ruled = {group for address, block in blocks(STACK) if "_security_group_" in address
                 for group in re.findall(r"data\.aws_security_group\.(\w+)", str(block["security_group_id"]))}
        self.assertLessEqual({"tasks", "restore_drill"}, ruled)
        self.assertEqual(self.shared("aws_security_group"), ruled)
        # The audit's runs, lanes' by their path, sign with it.
        self.assertEqual(self.shared("aws_kms_key"), {"audit_witness"})
        # Its tags are its settings, which the ceiling keeps from every CI role.
        self.assertEqual(self.shared("aws_s3_bucket"), {"state"})
        self.assertEqual(stack(BASE)["module"]["nat"]["providers"], {"aws": self.SHARED})


if __name__ == "__main__":
    unittest.main()

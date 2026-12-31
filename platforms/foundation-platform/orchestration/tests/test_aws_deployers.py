"""The deploy roles' names and environments, and what infra/aws-base marks as its own (contract ci.deployers). What a
mark and a role's path keep from the other deploy roles is the fixed layer's own test's (infra/aws-ci-root/tests)."""

from __future__ import annotations

import re
import unittest

import secrets_terraform
from aws_stack import BASE, STACK, blocks, contract, stack
from test_aws_ci_identity import ENVIRONMENTS, ROOT, ci

DEPLOYERS = ci()["deployers"]
ROLES = DEPLOYERS["roles"]


class TheDeployRoles(unittest.TestCase):
    def test_each_has_its_own_environment_on_main_and_the_apply_workflow_is_there(self) -> None:
        self.assertTrue((ROOT / DEPLOYERS["workflow"]).is_file())
        environments = [each["environment"] for each in ROLES.values()]
        self.assertEqual(len({*environments, ci()["environment"], ci()["iam"]["environment"]}), len(ROLES) + 2, "one environment, one role")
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
                readers = {reader.partition("[")[0] for reader in secrets_terraform.readers()[secret]}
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

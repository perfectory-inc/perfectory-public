"""The Lakekeeper principals' clients as SSM parameters under one customer managed key (W128 L2; infra/aws-lakekeeper
parameters.tf, root ADR-0624's 2026-12-04 note), against the readers in both stacks and the lane code.

- the key's policy lets each reader decrypt through SSM only the client secrets it names, and lets every declared
  lane's run role, the maintenance Spark task's execution role and the reconciler's execution role in by the
  names the platform stack gives those roles; only the client secret is a SecureString;
- no reader's IAM gives kms:Decrypt: a reader's IAM grants GetParameters on its own client's parameters (and the
  catalog's address), and the key's policy alone decides what it may decrypt;
- the stacks and the code name the parameters the same way (/<catalog>/principal/<principal>/<field>,
  /<catalog>/catalog/<field>), so a lane reads what the catalog's stack writes.
"""

from __future__ import annotations

import json
import sys
import unittest

import aws_stack
from aws_stack import body, statements

PLATFORM = aws_stack.PLATFORM
LAKEKEEPER = PLATFORM / "infra" / "aws-lakekeeper"
STACK = PLATFORM / "infra" / "aws"
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))

import collect_lane  # noqa: E402


def key_policy() -> dict:
    return body("data.aws_iam_policy_document.parameters_key", LAKEKEEPER)


def readers() -> dict:
    [content] = key_policy()["dynamic"]["statement"]
    return content


class TheKeyLetsEachReaderDecryptItsOwn(unittest.TestCase):
    def test_a_reader_decrypts_only_the_secrets_it_names_and_only_through_ssm(self) -> None:
        block = readers()
        self.assertEqual(block["for_each"], "${local.secret_readers}")
        [statement] = block["content"]
        self.assertEqual(statement["actions"], ["kms:Decrypt"])
        conditions = {condition["variable"]: condition for condition in statement["condition"]}
        self.assertEqual(set(conditions), {"aws:PrincipalArn", "kms:ViaService", "kms:EncryptionContext:PARAMETER_ARN"})
        self.assertEqual(conditions["kms:ViaService"]["values"], ["${local.via_ssm}"])
        self.assertEqual(conditions["kms:EncryptionContext:PARAMETER_ARN"]["test"], "StringEquals")
        self.assertEqual(conditions["kms:EncryptionContext:PARAMETER_ARN"]["values"],
                         '${[for principal in statement.value.principals : "${local.parameter_arn}/principal/${principal}/client_secret"]}')
        self.assertEqual(conditions["aws:PrincipalArn"]["values"], ["arn:aws:iam::${local.account}:role${statement.value.role}"])
        self.assertEqual(body("local.via_ssm", LAKEKEEPER), "ssm.${local.region}.amazonaws.com")

    def test_the_readers_are_the_platform_stack_s_roles_by_its_names(self) -> None:
        readers_text = body("local.secret_readers", LAKEKEEPER)
        # A lane's run role: infra/aws collect.tf names it <project>-<lane role> under the contract's run path.
        lane = aws_stack.stack(STACK)["resource"]["aws_iam_role"]["lane"]
        self.assertEqual((lane["name"], lane["path"]), ("${local.project}-${local.lane_role_suffix[each.key]}", "${local.contract.ecs.run_role_path}"))
        self.assertEqual(body("local.lane_role_suffix", LAKEKEEPER), body("local.lane_role_suffix", STACK))
        self.assertEqual(body("local.run_roles", LAKEKEEPER), "${local.platform.ecs.run_role_path}${local.platform.tags.project}")
        self.assertIn('"lane-${lane}" => {', readers_text)
        self.assertIn("role = \"${local.run_roles}-${local.lane_role_suffix[lane]}\", principals = [lane]", readers_text)
        spark = aws_stack.stack(STACK)["resource"]["aws_iam_role"]["maintenance_spark_execution"]
        self.assertEqual(spark["name"], "${local.project}-${local.contract.maintenance.spark_execution_role}")
        self.assertIn("${local.run_roles}-${local.platform.maintenance.spark_execution_role}", readers_text)
        self.assertIn('operator = { role = "/${aws_iam_role.reconciler_execution.name}", principals = [local.operator] }', readers_text)

    def test_ci_reads_and_writes_through_ssm_under_this_catalog_s_path(self) -> None:
        policy = statements("data.aws_iam_policy_document.parameters_key", LAKEKEEPER)
        for sid, actions, role in (("CiPlanRefreshes", ["kms:Decrypt"], "plan"), ("CiApplyWrites", ["kms:Decrypt", "kms:Encrypt"], "apply")):
            statement = policy[sid]
            self.assertEqual(statement["actions"], actions, sid)
            conditions = {condition["variable"]: condition["values"] for condition in statement["condition"]}
            self.assertEqual(conditions["aws:PrincipalArn"], [f"arn:aws:iam::${{local.account}}:role${{local.platform.ci.path}}${{local.platform.ci.{role}.role}}"])
            self.assertEqual(conditions["kms:ViaService"], ["${local.via_ssm}"])
            self.assertEqual(conditions["kms:EncryptionContext:PARAMETER_ARN"], ["${local.parameter_arn}/*"])

    def test_only_the_client_secret_is_encrypted_and_with_this_key(self) -> None:
        parameters = aws_stack.stack(LAKEKEEPER)["resource"]["aws_ssm_parameter"]
        self.assertEqual(sorted(parameters), ["catalog", "client_id", "client_secret"])
        self.assertEqual((parameters["client_secret"]["type"], parameters["client_secret"]["key_id"]),
                         ("SecureString", "${aws_kms_key.parameters.arn}"))
        for name in ("catalog", "client_id"):
            self.assertEqual(parameters[name]["type"], "String", name)
        self.assertTrue(aws_stack.stack(LAKEKEEPER)["resource"]["aws_kms_key"]["parameters"]["enable_key_rotation"])


class NoReaderDecryptsByItsIam(unittest.TestCase):
    def test_no_policy_of_either_stack_grants_kms_decrypt(self) -> None:
        for directory in (LAKEKEEPER, STACK):
            for address, block in aws_stack.blocks(directory):
                if not address.startswith("data.aws_iam_policy_document.") or address.endswith(".parameters_key"):
                    continue
                self.assertNotIn("kms:Decrypt", json.dumps(block), f"{directory.name}: {address}")

    def test_a_lane_reads_its_own_client_and_the_catalog_s_address(self) -> None:
        lane = body("data.aws_iam_policy_document.lane", STACK)
        [client] = [block for block in lane["dynamic"]["statement"] if block["content"][0]["sid"] == "ReadItsCatalogClient"]
        self.assertEqual(client["content"][0]["actions"], ["ssm:GetParameters"])
        self.assertEqual(client["content"][0]["resources"],
                         '${concat([for field in ["client_id", "client_secret"] : "${local.lakekeeper_parameters}/principal/${statement.value}/${field}"], local.lakekeeper_catalog)}')


class TheStacksAndTheCodeNameTheParametersAlike(unittest.TestCase):
    def test_the_names(self) -> None:
        parameters = aws_stack.stack(LAKEKEEPER)["resource"]["aws_ssm_parameter"]
        self.assertEqual(parameters["client_id"]["name"], "${local.parameter_path}/principal/${each.key}/client_id")
        self.assertEqual(parameters["client_secret"]["name"], "${local.parameter_path}/principal/${each.key}/client_secret")
        self.assertEqual(parameters["catalog"]["name"], "${local.parameter_path}/catalog/${each.key}")
        self.assertEqual(body("local.parameter_path", LAKEKEEPER), "/${local.name}")
        self.assertEqual(sorted(json.loads(json.dumps(body("local.catalog_parameters", LAKEKEEPER)))), sorted(collect_lane.CATALOG_FIELDS))
        self.assertEqual(collect_lane.client_parameters("c", "p"), {
            "client_id": "/c/principal/p/client_id", "client_secret": "/c/principal/p/client_secret",
            "token_uri": "/c/catalog/token_uri", "scope": "/c/catalog/scope", "catalog_uri": "/c/catalog/catalog_uri",
            "warehouse": "/c/catalog/warehouse"})
        # The platform stack: the catalog's name from the same contract, the same layout.
        self.assertEqual(body("local.lakekeeper_parameters", STACK),
                         "arn:aws:ssm:${local.contract.region}:${local.contract.account.id}:parameter/${local.lakekeeper_name}")
        self.assertEqual(body("local.lakekeeper_catalog", STACK),
                         '${[for field in ["token_uri", "scope", "catalog_uri", "warehouse"] : "${local.lakekeeper_parameters}/catalog/${field}"]}')
        maintenance = body("local.maintenance_client", STACK)
        self.assertIn("${local.lakekeeper_parameters}/principal/${local.maintenance.principal}/${field}", maintenance)
        self.assertIn("${local.lakekeeper_parameters}/catalog/${field}", maintenance)


if __name__ == "__main__":
    unittest.main()

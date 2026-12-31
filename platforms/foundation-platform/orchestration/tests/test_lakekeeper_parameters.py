"""The Lakekeeper principals' clients as SSM parameters under one customer managed key (W128 L2; infra/aws-lakekeeper
parameters.tf), against the readers in both stacks and the lane code.

- the key's policy hands the run roles' decryption (every lane's and the maintenance Spark task's) to IAM, through SSM
  only, and names the few other readers (the reconciler, CI) with the client secrets they decrypt; its size does not
  grow with the lanes, and rendered it stays under 90 % of KMS's 32,768 even where a plan cannot see it;
- each run role's IAM decrypts its own client secret alone (no lane decrypts another lane's), and no other IAM
  policy of either stack gives kms:Decrypt; only the client secret is a SecureString;
- the stacks and the code name the parameters the same way (/<catalog>/principal/<principal>/<field>,
  /<catalog>/catalog/<field>), so a lane reads what the catalog's stack writes.
"""

from __future__ import annotations

import json
import unittest

import aws_stack
from aws_stack import body, statements

PLATFORM = aws_stack.PLATFORM
LAKEKEEPER = PLATFORM / "infra" / "aws-lakekeeper"
STACK = PLATFORM / "infra" / "aws"

from foundation_dagster import collect_lane  # noqa: E402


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

    def test_the_run_roles_decryption_is_iam_s_and_the_policy_does_not_grow_with_the_lanes(self) -> None:
        # Decision E (2026-12-04): a statement per lane reached 88 % of KMS's 32,768 with 51 principals.
        delegated = statements("data.aws_iam_policy_document.parameters_key", LAKEKEEPER)["DelegateTheRunRoles"]
        self.assertEqual((delegated["actions"], delegated["principals"]),
                         (["kms:Decrypt"], [{"type": "AWS", "identifiers": ["arn:aws:iam::${local.account}:root"]}]))
        conditions = {condition["variable"]: condition for condition in delegated["condition"]}
        self.assertEqual(conditions["aws:PrincipalArn"]["values"], ["arn:aws:iam::${local.account}:role${local.platform.ecs.run_role_path}*"])
        self.assertEqual(conditions["kms:ViaService"]["values"], ["${local.via_ssm}"])
        self.assertEqual(conditions["kms:EncryptionContext:PARAMETER_ARN"]["values"], ["${local.parameter_arn}/principal/*/client_secret"])
        # The run roles sit under that path: the lanes', the maintenance Spark task's and the matching task's execution role.
        for name in ("lane", "maintenance_spark_execution", "matching_execution"):
            self.assertEqual(aws_stack.stack(STACK)["resource"]["aws_iam_role"][name]["path"], "${local.contract.ecs.run_role_path}", name)
        # No statement is made per lane.
        readers_text = body("local.secret_readers", LAKEKEEPER)
        self.assertNotIn("lane_principals", readers_text)
        self.assertNotIn("maintenance", readers_text)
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
        # basin_served_tables: the Basin table each bake lane still serves (basin.tf), plain text, until A9.
        self.assertEqual(sorted(parameters), ["basin_served_tables", "catalog", "client_id", "client_secret"])
        self.assertEqual((parameters["client_secret"]["type"], parameters["client_secret"]["key_id"]),
                         ("SecureString", "${aws_kms_key.parameters.arn}"))
        for name in ("basin_served_tables", "catalog", "client_id"):
            self.assertEqual(parameters[name]["type"], "String", name)
        self.assertTrue(aws_stack.stack(LAKEKEEPER)["resource"]["aws_kms_key"]["parameters"]["enable_key_rotation"])


class NoSecretHoldsAPrincipal(unittest.TestCase):
    def test_the_principals_clients_are_parameters_only(self) -> None:
        # W128 L2 (c): the Secrets Manager secrets (51 on 2026-12-04) went once the release that reads the parameters was live; a
        # principal's client in a secret again would be 0.40 USD a month each, and a second place to read it from.
        secrets = aws_stack.stack(LAKEKEEPER)["resource"].get("aws_secretsmanager_secret", {})
        for name, secret in secrets.items():
            self.assertNotIn("principal", f"{name} {secret.get('name', '')}", name)


class EachRunRoleDecryptsItsOwnAlone(unittest.TestCase):
    OWN = {
        "data.aws_iam_policy_document.lane": "${local.lakekeeper_parameters}/principal/${statement.value}/client_secret",
        # W135: a task lane's own task reads its lane's catalog client, as the lane's run role does.
        "data.aws_iam_policy_document.task_lane": "${local.lakekeeper_parameters}/principal/${statement.value}/client_secret",
        "data.aws_iam_policy_document.maintenance_spark_execution": '${local.maintenance_client["client_secret"]}',
        # The matching task injects its own principal's client, as the maintenance task does.
        "data.aws_iam_policy_document.matching_execution":
            '${local.matching_catalog["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_CLIENT_SECRET"]}',
        # The run that judges named tables reads as the checks' reader, one principal that writes no table.
        "data.aws_iam_policy_document.contract_check":
            "${local.lakekeeper_parameters}/principal/${local.contract.checks.catalog_principal}/client_secret",
        # The runs that take the tables to AWS Glue's catalog read the one in use as that reader too.
        "data.aws_iam_policy_document.table_move":
            "${local.lakekeeper_parameters}/principal/${local.contract.checks.catalog_principal}/client_secret",
    }

    def test_a_lane_role_cannot_decrypt_another_lane_s_parameter(self) -> None:
        found = {}
        for directory in (LAKEKEEPER, STACK):
            # A key's own policy is not an IAM grant: the parameters' key here, and each other key's (its own use).
            key_policies = {key["policy"][2:-len(".json}")] for key in aws_stack.stack(directory)["resource"].get("aws_kms_key", {}).values()}
            for address, block in aws_stack.blocks(directory):
                if not address.startswith("data.aws_iam_policy_document.") or address in key_policies:
                    continue
                if "kms:Decrypt" not in json.dumps(block):
                    continue
                self.assertIn(address, self.OWN, f"{directory.name}: {address} gives kms:Decrypt")
                grants = [statement for statement in block.get("statement", [])] + [
                    content for each in block.get("dynamic", {}).get("statement", []) for content in each["content"]]
                # The key of a snapshot shared for a lane's restored database is another account's, not the parameters'
                # (collect.tf UseTheSnapshotsKey, restored_database.py); it is held below to the lanes that restore one.
                [grant] = [statement for statement in grants if "kms:Decrypt" in statement.get("actions", [])
                           and statement.get("sid") != "UseTheSnapshotsKey"]
                self.assertEqual(grant["actions"], ["kms:Decrypt"], address)
                conditions = {condition["variable"]: condition for condition in grant["condition"]}
                self.assertEqual(conditions["kms:ViaService"]["test"], "StringEquals", address)
                self.assertEqual((conditions["kms:EncryptionContext:PARAMETER_ARN"]["test"], conditions["kms:EncryptionContext:PARAMETER_ARN"]["values"]),
                                 ("StringEquals", [self.OWN[address]]), address)
                found[address] = grant
        self.assertEqual(sorted(found), sorted(self.OWN))
        # The lane's grant is of the lane the policy is for: its for_each gives the lane's own id (each.key) alone.
        lane = body("data.aws_iam_policy_document.lane", STACK)
        [decrypt] = [each for each in lane["dynamic"]["statement"] if each["content"][0]["sid"] == "DecryptItsClientSecret"]
        self.assertEqual(decrypt["for_each"], "${contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []}")
        [snapshot] = [each for each in lane["dynamic"]["statement"] if each["content"][0]["sid"] == "UseTheSnapshotsKey"]
        self.assertEqual(snapshot["for_each"],
                         "${try(each.value.restored_databases, null) == null ? [] : [each.value.restored_databases]}")
        self.assertEqual(snapshot["content"][0]["resources"], "${distinct([for each in statement.value : each.snapshot_key])}")
        task = body("data.aws_iam_policy_document.task_lane", STACK)
        [decrypt] = [each for each in task["dynamic"]["statement"] if each["content"][0]["sid"] == "DecryptItsClientSecret"]
        self.assertEqual(decrypt["for_each"], "${contains(keys(local.lakekeeper_lanes), each.key) ? [each.key] : []}")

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

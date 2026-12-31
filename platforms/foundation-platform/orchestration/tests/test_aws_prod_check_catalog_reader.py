"""lake-snapshot's reader principal in the catalog's stack (infra/aws-lakekeeper): what it selects, whose role decrypts its
client, and which security group the catalog admits. Split from test_aws_prod_check.py, whose stacks it reads."""

import unittest

import aws_stack
from aws_stack import body, statements
from test_aws_prod_check_stack import LAKEKEEPER, STACK


class TheCatalogKnowsTheReader(unittest.TestCase):
    def test_a_reader_selects_every_declared_table_and_nothing_else(self):
        readers = body("local.readers", LAKEKEEPER)
        self.assertEqual(readers, "${length(local.declared.tables) == 0 ? {} : {\n    (local.platform.checks.catalog_principal) = local.platform.ci.check.task.role\n  }}")
        self.assertIn("local.reader_principals", body("local.principals", LAKEKEEPER))
        self.assertIn("{ for name in keys(local.readers) : name => { select = local.declared.tables } }", body("local.grants", LAKEKEEPER))

    def test_a_reader_enters_as_its_own_role_and_only_this_catalog(self):
        entry = statements("data.aws_iam_policy_document.catalog_entry", STACK)
        self.assertEqual({sid: each["actions"] for sid, each in entry.items()},
                         {"AskForItsOwnTokenForTheCatalog": ["sts:GetWebIdentityToken"], "ReadTheCatalogsAddress": ["ssm:GetParameters"]})
        self.assertEqual([(each["test"], each["variable"], each["values"]) for each in entry["AskForItsOwnTokenForTheCatalog"]["condition"]],
                         [("ForAllValues:StringEquals", "sts:IdentityTokenAudience", ["${local.lakekeeper_name}"]),
                          ("Null", "sts:IdentityTokenAudience", ["false"])])
        self.assertEqual(body("local.catalog_settings", LAKEKEEPER)["LAKEKEEPER__OPENID_PROVIDERS__AWS__AUDIENCE"], "${local.name}")
        policy = "${data.aws_iam_policy_document.catalog_entry.json}"
        for role in ("check_catalog", "contract_check"):
            self.assertEqual(body(f"aws_iam_role_policy.{role}", STACK)["policy"], policy)
        self.assertEqual(body("data.aws_iam_policy_document.load", STACK)["source_policy_documents"], [policy])

    def test_the_catalog_names_each_reader_s_role_as_the_platform_makes_it(self):
        roles = body("local.roles", LAKEKEEPER)
        for role in ("${role}", "${local.platform.checks.load.task_role}"):
            self.assertIn(f'"arn:aws:iam::${{local.account}}:role/{role}"', roles)
        self.assertIn('"${local.run_role}${local.platform.contract_check.role}"', roles)
        self.assertEqual(body("local.run_role", LAKEKEEPER), "arn:aws:iam::${local.account}:role${local.platform.ecs.run_role_path}${local.project}-")
        made = aws_stack.stack(STACK)["resource"]["aws_iam_role"]
        self.assertEqual((made["contract_check"]["name"], made["contract_check"]["path"]),
                         ("${local.project}-${local.contract.contract_check.role}", "${local.contract.ecs.run_role_path}"))
        self.assertEqual(made["task_lane"]["name"], "${local.project}-${each.value.role}-task")
        self.assertIn('"${local.run_role}${local.collect.lanes[lane].role}-task"', roles)

    def test_the_catalog_admits_the_checks_group(self):
        group = body("data.aws_security_group.platform_checks", LAKEKEEPER)
        self.assertEqual((group["lifecycle"], group["name"]), ([{"enabled": "${length(local.readers) > 0}"}], "${local.platform.ci.check.task.security_group}"))
        self.assertEqual(body("aws_security_group.check", STACK)["name"], "${local.contract.ci.check.task.security_group}")
        self.assertIn('length(local.readers) > 0 ? { checks = data.aws_security_group.platform_checks.id, load = data.aws_security_group.platform_load.id } : {}',
                      body("aws_vpc_security_group_ingress_rule.catalog", LAKEKEEPER)["for_each"])
        load = body("aws_vpc_security_group_egress_rule.load_to_catalog", LAKEKEEPER)
        self.assertEqual((load["security_group_id"], load["referenced_security_group_id"], load["lifecycle"]),
                         ("${data.aws_security_group.platform_load.id}", "${aws_security_group.catalog.id}", [{"enabled": "${length(local.readers) > 0}"}]))
        self.assertEqual(body("data.aws_security_group.platform_load", LAKEKEEPER)["name"], "${local.platform.checks.load.security_group}")
        egress = body("aws_vpc_security_group_egress_rule.checks_to_catalog", LAKEKEEPER)
        self.assertEqual((egress["from_port"], egress["referenced_security_group_id"], egress["lifecycle"]),
                         ("${local.catalog.port}", "${aws_security_group.catalog.id}", group["lifecycle"]))

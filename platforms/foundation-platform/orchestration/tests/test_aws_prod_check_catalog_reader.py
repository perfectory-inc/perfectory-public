"""lake-snapshot's reader principal in the catalog's stack (infra/aws-lakekeeper): what it selects, whose role decrypts its
client, and which security group the catalog admits. Split from test_aws_prod_check.py, whose stacks it reads."""

import unittest

from aws_stack import body
from test_aws_prod_check_stack import LAKEKEEPER, STACK


class TheCatalogKnowsTheReader(unittest.TestCase):
    def test_a_reader_selects_every_declared_table_and_nothing_else(self):
        readers = body("local.readers", LAKEKEEPER)
        self.assertEqual(readers, "${length(local.declared.tables) == 0 ? {} : {\n    (local.platform.checks.catalog_principal) = local.platform.ci.check.task.role\n  }}")
        self.assertIn("local.reader_principals", body("local.principals", LAKEKEEPER))
        lanes = body("local.reconciler_declaration", LAKEKEEPER)["lanes"]
        self.assertIn("{ for name in keys(local.readers) : local.user_id[name] => { select = local.declared.tables } }", lanes)

    def test_only_the_reader_s_own_role_decrypts_its_client(self):
        self.assertIn('{ for name, role in local.readers : "reader-${name}" => { role = "/${role}", principals = [name] } }',
                      body("local.secret_readers", LAKEKEEPER))
        # Round 2's catalog flow: the load task reads the same client, and the key lets its role decrypt that one.
        self.assertIn('{ for name in keys(local.readers) : "load-${name}" => { role = "/${local.platform.checks.load.task_role}", principals = [name] } }',
                      body("local.secret_readers", LAKEKEEPER))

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

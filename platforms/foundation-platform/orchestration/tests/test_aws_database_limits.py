"""Every login of the platform database either carries its limits or is named here with why it carries none.

A statement whose caller gave up holds one of a service's few connections until it ends, and an idle open transaction
holds its locks and vacuum back. The limits are the role's own (ALTER ROLE ... SET), where the role is made, so a service
sets none and a new login cannot be made without either deciding them or saying here why not.
"""

from __future__ import annotations

import re
import unittest

import aws_stack

LIMITS = ("statement_timeout", "idle_in_transaction_session_timeout")
MIGRATES = "a migration builds an index for as long as it takes"
LOADS = "a load or a daily job: one task that ends by itself, with statements longer than a screen's"
WITHOUT = {
    "app_user": LOADS,  # Dagster and its run tasks (database-bootstrap.sql's psql variable)
    "foundation_api": LOADS,  # the lanes' runtime login on AWS; the staff API logs in as foundation_staff
    "foundation_publisher": LOADS,
    "foundation_audit_importer": LOADS,
    "foundation_operator_requests": LOADS,
    "foundation_member_erase": LOADS,
    "foundation_member_import": LOADS,
    "foundation_listing_eraser": LOADS,
    "foundation_listing_holder": LOADS,
    "foundation_listing_import": LOADS,
    "foundation_broker_roster": LOADS,
    "foundation_migrator": MIGRATES,
    "gongzzang_migrator": MIGRATES,
    "identity_migrator": MIGRATES,
    "identity_provisioner": LOADS,
    "identity_policy_worker": "it has no task on AWS",
    "zitadel_config": "OpenTofu's state: it waits on the state's lock",
}


def logins() -> dict[str, dict[str, str]]:
    """Each login the stack's bootstraps make, and the limits set on it."""
    found: dict[str, dict[str, str]] = {}
    for path in sorted((*aws_stack.BASE.glob("*bootstrap.sql"), *aws_stack.STACK.glob("*bootstrap.sql"))):
        sql = re.sub(r"--.*", "", path.read_text(encoding="utf-8"))
        for name in re.findall(r"ALTER ROLE :?\"?(\w+)\"? WITH LOGIN", sql):
            found[name] = dict(re.findall(rf"ALTER ROLE {name} SET (\w+) = '(\w+)';", sql))
    return found


class EveryLoginHasItsLimits(unittest.TestCase):
    def test_a_login_carries_both_limits_or_is_named_without(self) -> None:
        found = logins()
        self.assertLessEqual(set(WITHOUT), set(found), "a login named here is made no more")
        for name, limits in found.items():
            with self.subTest(login=name):
                self.assertEqual(sorted(limits), [] if name in WITHOUT else sorted(LIMITS))

    def test_zitadel_s_migrations_lift_the_statement_limit(self) -> None:
        source = (aws_stack.STACK / "identity.tf").read_text(encoding="utf-8")
        self.assertIn('{ name = "ZITADEL_DATABASE_POSTGRES_OPTIONS", value = "-cstatement_timeout=0" }', source)
        self.assertEqual(source.count("local.zitadel_environment, local.zitadel_migrates"), 2)

    def test_openfga_s_migrations_lift_the_statement_limit_and_its_service_does_not(self) -> None:
        source = (aws_stack.STACK.parent / "aws-lakekeeper" / "authz.tf").read_text(encoding="utf-8")
        migrate, serve = source.split('resource "aws_ecs_task_definition" "authz" {')
        self.assertIn('[{ name = "PGOPTIONS", value = "-cstatement_timeout=0" }]', migrate)
        self.assertNotIn("PGOPTIONS", serve)


CATALOG = aws_stack.STACK.parent / "aws-lakekeeper"


class TheDatabaseLogHoldsNoPassword(unittest.TestCase):
    """The databases log each slow statement (contract database.slow_statements), so no password may be in one."""

    def test_a_password_is_a_bound_value_and_never_in_a_statement(self) -> None:
        for path in (*sorted((*aws_stack.BASE.glob("*bootstrap.sql"), *aws_stack.STACK.glob("*bootstrap.sql"))), CATALOG / "database-bootstrap.sql"):
            with self.subTest(file=path.name):
                sql = re.sub(r"--.*", "", path.read_text(encoding="utf-8"))
                self.assertNotIn(" PASSWORD ", sql)
                logins = re.findall(r"ALTER ROLE (\S+) WITH LOGIN", sql)
                set_for = re.findall(r"set_password\((\S+), \$1\) \\bind :\w+ \\g", sql)
                self.assertEqual([name.strip(":\"") for name in logins], [name.strip(":'") for name in set_for])

    def test_each_bootstrap_reads_the_password_function_first(self) -> None:
        for path in sorted((*aws_stack.BASE.glob("*.tf"), *aws_stack.STACK.glob("*.tf"), *CATALOG.glob("*.tf"))):
            source = path.read_text(encoding="utf-8")
            for name in re.findall(r'file\("\$\{path\.module\}/([\w-]*bootstrap\.sql)"\)', source):
                with self.subTest(file=path.name, sql=name):
                    self.assertRegex(source, r'"\$\{(local\.role_password_sql|file\("\$\{path\.module\}/\.\./aws-base/role-password\.sql"\))\}'
                                             r'\$\{file\("\$\{path\.module\}/' + re.escape(name))

    def test_both_databases_log_slow_statements_without_their_values(self) -> None:
        parameters = aws_stack.contract()["database"]["slow_statements"]["parameters"]
        self.assertEqual({name: parameters[name] for name in ("log_parameter_max_length", "log_error_verbosity", "log_min_error_statement")},
                         {"log_parameter_max_length": "0", "log_error_verbosity": "terse", "log_min_error_statement": "panic"})
        for stack, name in ((aws_stack.BASE, "platform"), (CATALOG, "catalog")):
            with self.subTest(database=name):
                database = aws_stack.body(f"aws_db_instance.{name}", stack)
                self.assertEqual(database["enabled_cloudwatch_logs_exports"], ["postgresql"])
                self.assertIn("aws_cloudwatch_log_group.database", str(database["depends_on"]))
                [group] = aws_stack.body(f"aws_db_parameter_group.{name}", stack)["dynamic"]["parameter"]
                self.assertIn("database.slow_statements.parameters", group["for_each"])
        self.assertEqual(aws_stack.contract()["database"]["log_group"],
                         f"/aws/rds/instance/{aws_stack.contract()['database']['identifier']}/postgresql")


class ZitadelsRequestLinesAreMetrics(unittest.TestCase):
    def test_its_lines_are_json_and_name_nobody(self) -> None:
        source = (aws_stack.STACK / "identity.tf").read_text(encoding="utf-8")
        self.assertIn('{ name = "ZITADEL_INSTRUMENTATION_LOG_FORMAT", value = "json" }', source)
        self.assertIn('{ name = "ZITADEL_INSTRUMENTATION_LOG_MASK_KEYS", value = "loginName,username" }', source)
        # The mail's reset code and the login page's login names stay out of the logs.
        self.assertIn('{ name = "ZITADEL_LOG_LEVEL", value = "error" }', source)
        self.assertIn('{ name = "LOG_LEVEL", value = "warn" }', source)
        self.assertIn("console.log=()=>{}", source)


if __name__ == "__main__":
    unittest.main()

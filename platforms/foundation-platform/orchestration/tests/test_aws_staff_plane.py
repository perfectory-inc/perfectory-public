"""The staff plane on AWS (infra/aws staff.tf, contract `staff`, W130): foundation-api and the Dawneer console in one task."""

import json
import unittest

import aws_stack
from aws_stack import blocks, body, references

PLATFORM = aws_stack.STACK.parent.parent
STAFF = aws_stack.contract()["staff"]


def container(name: str) -> str:
    definitions = body("aws_ecs_task_definition.staff")["container_definitions"]
    start = definitions.index(f'name      = "{name}"')
    following = definitions.find("name      = ", start + 1)
    return definitions[start:following] if following != -1 else definitions[start:]


class StaffPlaneOnAws(unittest.TestCase):
    def test_it_runs_once_both_images_exist_and_the_issuer_serves(self) -> None:
        # Dawneer reads the issuer's discovery document when it starts and stops without it.
        self.assertEqual(body("local.staff_runs"),
                         "${var.runtime_image != null && var.console_image != null && local.identity_runs && local.identity.serving && local.staff.serving}")
        for address in ("aws_ecs_task_definition.staff", "aws_ecs_service.staff", "aws_iam_role.staff", "aws_iam_role.staff_execution"):
            self.assertIn("local.staff_runs", references(body(address)), address)

    def test_nothing_comes_in_and_it_goes_out_to_the_tunnel_s_edge_and_the_dagster_webserver_besides_the_tasks_group(self) -> None:
        ingress = [address for address, value in blocks() if address.startswith("aws_vpc_security_group_ingress_rule.")
                   and value.get("security_group_id") == "${aws_security_group.staff.id}"]
        self.assertEqual(ingress, [])
        egress = [address for address, value in blocks() if address.startswith("aws_vpc_security_group_egress_rule.")
                  and value.get("security_group_id") == "${aws_security_group.staff.id}"]
        # The Dagster webserver's port (the operator switches) and the console tunnel's edge port, at the cutover only.
        self.assertEqual(egress, ["aws_vpc_security_group_egress_rule.staff_dagster", "aws_vpc_security_group_egress_rule.staff_tunnel"])
        network = body("aws_ecs_service.staff")["network_configuration"][0]
        self.assertFalse(network["assign_public_ip"])
        self.assertEqual(network["security_groups"], ["${aws_security_group.tasks.id}", "${aws_security_group.staff.id}"])

    def test_both_listen_on_the_task_s_loopback_and_the_console_calls_the_api_there(self) -> None:
        self.assertIn('{ name = "FOUNDATION_PLATFORM_API_BIND_ADDR", value = "127.0.0.1:${local.staff_service.api_port}" }', container("api"))
        console = container("console")
        self.assertIn('{ name = "DAWNEER_BIND", value = "127.0.0.1:${local.staff_service.console_port}" }', console)
        self.assertIn('{ name = "DAWNEER_FOUNDATION_API_BASE_URL", value = "http://127.0.0.1:${local.staff_service.api_port}" }', console)
        self.assertIn('{ containerName = "api", condition = "HEALTHY" }', console)
        self.assertIn('healthCheck', container("api"))

    def test_the_database_urls_carry_no_password_and_identity_api_is_on_the_loopback(self) -> None:
        for name, secret, key in (("api", "foundation_runtime", "password"), ("console", "staff_session", "password"), ("identity", "identity_database", "api")):
            text = container(name)
            self.assertIn(f'{{ name = "PGPASSWORD", valueFrom = "${{aws_secretsmanager_secret.{secret}.arn}}:{key}::" }}', text)
            for url in [line for line in text.splitlines() if "postgres://" in line]:
                self.assertNotIn(":${", url.split("postgres://", 1)[1].split("@", 1)[0], name)
        # 2026-12-10: foundation-api takes an identity address only over HTTPS or on the loopback (fail-closed); a private
        # name over plain HTTP stopped every start. identity-api listens on the task's loopback, foundation-api waits for it.
        self.assertEqual(body("local.staff_identity_api"), "http://127.0.0.1:${local.identity_service.api_port}")
        self.assertIn('{ name = "IDENTITY_API_BIND_ADDR", value = "127.0.0.1:${local.identity_service.api_port}" }', container("identity"))
        self.assertIn('{ containerName = "identity", condition = "HEALTHY" }', container("api"))
        self.assertIn("aws_secretsmanager_secret.identity_database.arn", json.dumps(body("data.aws_iam_policy_document.staff_execution")))

    def test_the_console_s_client_is_a_top_level_key_of_the_identity_results(self) -> None:
        # ECS takes a secret's JSON key by its top-level name only.
        console = container("console")
        for key in ("client_id", "client_secret"):
            self.assertIn(f":${{local.staff.console_name}}_{key}::", console)
        zitadel = (PLATFORM / "infra" / "identity-zitadel" / "main.tf").read_text(encoding="utf-8")
        for key in ("client_id", "client_secret"):
            self.assertIn(f'"${{name}}_{key}" => app.{key}', zitadel)
        applications = json.loads((PLATFORM.parent / "identity-platform" / "config" / "staff-console-applications.v1.json").read_text(encoding="utf-8"))
        self.assertIn(STAFF["console_name"], [app["name"] for app in applications["applications"] if not app.get("dev_mode")])

    def test_the_bootstrap_makes_the_session_login_and_its_table(self) -> None:
        bootstrap = (aws_stack.STACK / "foundation-bootstrap.sql").read_text(encoding="utf-8")
        self.assertIn(f"CREATE ROLE {STAFF['session_username']}", bootstrap)
        self.assertIn(f"CREATE SCHEMA IF NOT EXISTS tower_sessions AUTHORIZATION {STAFF['session_username']}", bootstrap)
        self.assertIn(f"ALTER TABLE tower_sessions.session OWNER TO {STAFF['session_username']}", bootstrap)
        definition = body("aws_ecs_task_definition.database_bootstrap")["container_definitions"]
        self.assertIn('{ name = "DAWNEER_SESSION_PASSWORD", valueFrom = "${aws_secretsmanager_secret.staff_session.arn}:password::" }', definition)
        self.assertIn("session_password", body("terraform_data.database_bootstrap")["triggers_replace"])


if __name__ == "__main__":
    unittest.main()


class TheConsoleCutover(unittest.TestCase):
    # W130c: one contract flag moves the console: the staff task joins the console tunnel and writes map edits with its
    # own token, and the host's deploy stops its console. On since the cutover release.
    def test_one_flag_turns_every_part_on(self) -> None:
        self.assertTrue(aws_stack.contract()["staff"]["console_cutover"])
        self.assertEqual(body("local.staff_cutover"), "${local.staff_runs && local.staff.console_cutover}")
        for address in ("data.aws_secretsmanager_secret.staff_tunnel", "aws_vpc_security_group_egress_rule.staff_tunnel"):
            self.assertIn("local.staff_cutover", references(body(address)), address)
        definitions = body("aws_ecs_task_definition.staff")["container_definitions"]
        self.assertIn("local.staff_cutover ? [", definitions)
        self.assertIn('{ name = "TUNNEL_TOKEN", valueFrom = data.aws_secretsmanager_secret.staff_tunnel[0].arn }', definitions)
        self.assertIn("aws_secretsmanager_secret.source[local.staff_map_edit_slot].arn", definitions)

    def test_the_one_time_wait_for_the_first_mint_is_gone(self) -> None:
        # The bridge of #2269 (cleanup ledger 2026-12-11): the slot holds its value since 17:41Z 2026-12-10 and later
        # mints rotate it in place, so the task definition waits on nothing.
        self.assertNotIn("staff_token_minted", (PLATFORM / "infra" / "aws" / "staff.tf").read_text(encoding="utf-8"))
        self.assertFalse((PLATFORM / "infra" / "aws" / "wait-for-minted-slot.sh").exists())
        self.assertNotIn("depends_on", body("aws_ecs_task_definition.staff"))

    def test_its_token_slot_is_the_contract_s_and_only_the_staff_execution_role_reads_it(self) -> None:
        collect = aws_stack.contract()["collect"]
        self.assertEqual(collect["source_secrets"][body("local.staff_map_edit_slot")], aws_stack.contract()["staff"]["map_edit_write_slot"])
        self.assertIn("perfectory-platform-staff-execution", json.dumps(body("data.aws_iam_policy_document.source_secret")))
        # Minted by the flip, and so bound to the gateway's write_token_binding, which it takes from the host.
        self.assertEqual(collect["minted_source_secrets"][body("local.staff_map_edit_slot")],
                         {"length": 48, "gateway": "map_edit_gateway", "binding": "write_token_binding"})

    def test_the_host_stops_its_console_when_the_flag_is_on(self) -> None:
        release = (PLATFORM / "scripts" / "deploy" / "foundation-release.sh").read_text(encoding="utf-8")
        start = release.index("start_console() {")
        cutover = release.index('console-on-aws.sh" "${runtime}" && return 0', start)
        self.assertLess(cutover, release.index("--profile console up", start))
        stop = (PLATFORM / "scripts" / "deploy" / "console-on-aws.sh").read_text(encoding="utf-8")
        self.assertLess(stop.index('["staff"]["console_cutover"]'), stop.index("--profile console rm --stop --force dawneer console-tunnel"))

    def test_the_operator_switches_reach_the_dagster_webserver_by_its_private_name_and_nothing_else_does(self) -> None:
        # The webserver's own group lets in its port from the staff group alone, at the cutover.
        into = {address: value for address, value in blocks() if address.startswith("aws_vpc_security_group_ingress_rule.")
                and value.get("security_group_id") == "${aws_security_group.webserver.id}"}
        self.assertEqual(list(into), ["aws_vpc_security_group_ingress_rule.webserver_from_staff"])
        rule = into["aws_vpc_security_group_ingress_rule.webserver_from_staff"]
        self.assertEqual(rule["referenced_security_group_id"], "${aws_security_group.staff.id}")
        self.assertEqual(rule["from_port"], "${local.dagster_webserver_port}")
        self.assertIn("local.staff_cutover", references(rule))
        out = body("aws_vpc_security_group_egress_rule.staff_dagster")
        self.assertEqual(out["referenced_security_group_id"], "${aws_security_group.webserver.id}")
        self.assertIn("local.staff_cutover", references(out))
        # The api's address is the webserver's Cloud Map name; only the webserver's service registers it.
        self.assertIn('{ name = "FOUNDATION_PLATFORM_DAGSTER_API_URL", value = "http://${aws_service_discovery_service.webserver.name}.${local.dagster.namespace}:${local.dagster_webserver_port}" }', container("api"))
        self.assertIn('each.key == "webserver" ? [aws_service_discovery_service.webserver.arn] : []', json.dumps(body("aws_ecs_service.dagster")).replace('\\"', '"'))

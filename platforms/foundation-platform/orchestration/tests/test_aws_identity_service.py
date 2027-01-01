"""Identity on AWS (infra/aws identity.tf; owner 2026-12-08 D2: a fresh Zitadel v4): the master key never changes, the
first tokens are written by the setup task alone, the owner's first password and the admin token never reach the
service, and nothing runs before the release's identity image (whose record mirrored Zitadel's images)."""

import ipaddress
import json
import re
import shutil
import subprocess
import unittest

import aws_stack
from aws_stack import blocks, body, reaching, references, statements

RUNNING = ("aws_ecs_task_definition.identity_setup", "aws_ecs_task_definition.identity_migrate",
           "aws_ecs_task_definition.identity", "aws_ecs_service.identity", "terraform_data.identity_setup",
           "terraform_data.identity_migrate", "aws_iam_role.identity_setup", "aws_iam_role.identity_service",
           "aws_ecs_task_definition.identity_config", "terraform_data.identity_config", "aws_iam_role.identity_config")


def text(address: str) -> str:
    return json.dumps(body(address))


class IdentityOnAws(unittest.TestCase):
    def test_every_kind_of_stored_password_opens(self) -> None:
        source = (aws_stack.STACK / "identity.tf").read_text(encoding="utf-8")
        self.assertIn('{ name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_VERIFIERS", value = "bcrypt,argon2" }', source)
        # What the old login server made its members' of.
        self.assertIn('{ name = "ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_LIMITS_ARGON2_MINMEMORY", value = "7168" }', source)
        made = dict(re.findall(r'"ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_HASHER_(\w+)", value = "(\w+)"', source))
        self.assertEqual(made["ALGORITHM"], "argon2id")
        # OWASP's least for argon2id.
        self.assertGreaterEqual(int(made["MEMORY"]), 19456)
        self.assertGreaterEqual(int(made["TIME"]), 2)

    def test_no_apply_can_make_a_second_master_key(self) -> None:
        made = [address for address in dict(aws_stack.blocks()) if "identity_masterkey" in address]
        self.assertEqual(made, ["aws_secretsmanager_secret.identity_masterkey"])
        for address in ("aws_ecs_service.identity", "terraform_data.identity_setup", "terraform_data.database_bootstrap"):
            self.assertFalse([name for name in references(body(address)) if "identity_masterkey" in name], address)

    def test_a_line_of_the_contract_lets_a_staff_member_back_in_and_says_what_it_did(self) -> None:
        """The line reaches the configuration run, names no one in this public repository, and its output is readable."""
        self.assertIn("local.contract.identity.recoveries", text("local.identity_config_inputs"))
        for line in aws_stack.contract()["identity"]["recoveries"]:
            self.assertRegex(line["user"], r"^(owner|[0-9]{6,32})$")
        provisioner = json.dumps(body("terraform_data.recovery", aws_stack.STACK.parent / "identity-zitadel")["provisioner"])
        self.assertNotIn("var.admin_token", provisioner)  # a sensitive value there hides everything the run says

    def test_a_line_of_the_contract_signs_an_organization_out_and_always_turns_it_on_again(self) -> None:
        self.assertIn("local.contract.identity.sign_outs", text("local.identity_config_inputs"))
        script = json.dumps(body("terraform_data.sign_out", aws_stack.STACK.parent / "identity-zitadel")["provisioner"])
        self.assertNotIn("var.admin_token", script)  # a sensitive value there hides everything the run says
        self.assertLess(script.index("trap 'switch ActivateOrganization"), script.index("switch DeactivateOrganization"))

    def test_a_person_reading_the_administrator_token_is_an_alarm(self) -> None:
        # Root, an IAM user or an Identity Center role; a task's or the deployment's role is none of them. Read-only calls
        # need the rule state that asks for every management event.
        rule = body("aws_cloudwatch_event_rule.identity_tokens_read")
        self.assertEqual(rule["state"], "ENABLED_WITH_ALL_CLOUDTRAIL_MANAGEMENT_EVENTS")
        pattern = json.dumps(rule["event_pattern"])
        for needle in ("GetSecretValue", "BatchGetSecretValue", "AWSReservedSSO_", "Root", "IAMUser", "secrets.tokens"):
            self.assertIn(needle, pattern)
        self.assertNotIn("AssumedRole", pattern)
        self.assertEqual(body("aws_cloudwatch_event_target.identity_tokens_read")["arn"], "${aws_sns_topic.alarms.arn}")

    def test_the_owner_signs_in_with_an_address_from_a_private_slot_and_staff_sign_in_in_their_organization(self) -> None:
        # The address is a person's: a slot this stack first writes empty and never the repository; only the config task
        # reads it, and a put is a new configuration.
        self.assertEqual(body("aws_secretsmanager_secret.identity_staff_owner")["name"], "${local.identity.secrets.staff_owner}")
        self.assertEqual(body("aws_secretsmanager_secret_version.identity_staff_owner")["secret_string_wo"], "{}")
        self.assertIn("${aws_secretsmanager_secret.identity_staff_owner.arn}", text("local.identity_execution_secrets"))
        config = text("aws_ecs_task_definition.identity_config")
        self.assertIn("TF_VAR_staff_owner", config)
        self.assertIn("STAFF_OWNER_VERSION", config)
        addresses = set(re.findall(r"[\w.+-]+@perfectory\.io", json.dumps(aws_stack.contract()["identity"])))
        self.assertEqual(addresses - {"no-reply@perfectory.io"}, set())
        # In Zitadel: renamed once, while still under the setup name, by one call; the address never leaves the
        # sensitive value.
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        rename = json.dumps(body("terraform_data.owner_login", zitadel))
        for needle in ("zitadel.user.v2.UserService/UpdateHumanUser", "isVerified", "local.owner_rename"):
            self.assertIn(needle, rename)
        self.assertIs(body("zitadel_login_policy.staff", zitadel)["disable_login_with_email"], False)
        # Dawneer and Access ask for the staff organization, by the results' and the Access client's org id.
        self.assertIn("staff_org_id::", text("aws_ecs_task_definition.staff"))
        self.assertIn("terraform_data.identity_config", json.dumps(body("aws_ecs_service.staff")["depends_on"]))
        edge = (aws_stack.STACK.parent / "identity-edge" / "console-edge.tf").read_text(encoding="utf-8")
        self.assertIn("urn:zitadel:iam:org:id:${local.access_client.org_id}", edge)

    def test_two_tasks_write_a_secret_each_and_nothing_else(self) -> None:
        self.assertEqual(statements("data.aws_iam_policy_document.identity_setup"), {"StoreTheFirstTokens": {
            "sid": "StoreTheFirstTokens", "actions": ["secretsmanager:PutSecretValue"],
            "resources": ["${aws_secretsmanager_secret.identity_tokens.arn}"]}})
        self.assertEqual(statements("data.aws_iam_policy_document.identity_config"), {"StoreTheResults": {
            "sid": "StoreTheResults", "actions": ["secretsmanager:PutSecretValue"],
            # W130c: Cloudflare Access's client apart, the one secret the Cloudflare apply reads (contract staff.access).
            "resources": ["${aws_secretsmanager_secret.identity_results.arn}", "${aws_secretsmanager_secret.access_client.arn}",
                          # Round 2 of the load test: the login flow's machine users' clients, apart again.
                          "${aws_secretsmanager_secret.identity_load_clients.arn}",
                          # The old Gongzzang members' import's machine user's token (member-import.tf), apart again.
                          "${aws_secretsmanager_secret.identity_member_import.arn}",
                          # Account linking's machine user's token (identity-internal.tf), apart again.
                          "${aws_secretsmanager_secret.identity_member_link.arn}",
                          # The next run's own token and the login page's, new each period (contract identity.zitadel.token_months).
                          "${aws_secretsmanager_secret.identity_tokens.arn}"]},
            # The edge probe's sign-in check's member app (edge-probe.tf): public values, a plain parameter.
            # The staff accounts screen's key (staff.tf InjectTheStaffRights).
            "StoreTheSignInProbeAndTheStaffRights": {
                "sid": "StoreTheSignInProbeAndTheStaffRights", "actions": ["ssm:PutParameter"],
                "resources": ["${aws_ssm_parameter.identity_sign_in_probe.arn}", "${aws_ssm_parameter.identity_staff_rights.arn}"]}})
        writers = sorted(address for address, value in blocks() if "secretsmanager:PutSecretValue" in json.dumps(value))
        # The member import lane's run writes the restored copy's address, no identity secret (collect.tf HandTheCopiesOn).
        self.assertEqual(writers, ["data.aws_iam_policy_document.identity_config", "data.aws_iam_policy_document.identity_setup",
                                   "data.aws_iam_policy_document.lane"])
        lane = json.dumps(body("data.aws_iam_policy_document.lane"))
        self.assertIn("secret:${statement.value.source_secret}-*", lane)
        self.assertNotIn("identity", lane)
        for written in ("identity_tokens", "identity_results", "access_client", "identity_load_clients", "identity_member_import",
                        "identity_member_link"):
            self.assertNotIn(f"aws_secretsmanager_secret_version.{written}", dict(blocks()))

    def test_access_signs_in_through_a_zitadel_project_that_refuses_anyone_without_its_role(self) -> None:
        # W130c decision B: the list lives only in Zitadel; Access allows this client's logins (infra/identity-edge).
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        project = body("zitadel_project.access", zitadel)
        self.assertIs(project["project_role_check"], True)
        self.assertEqual(body("zitadel_project_role.access", zitadel)["role_key"], "${local.access.role}")
        self.assertIn({"name": "TF_VAR_staff_grants",
                       "value": '${file("${local.identity_platform}/config/staff-grants.v1.json")}'},
                      body("local.identity_config_inputs"))

    def test_the_configuration_makes_the_first_administrator_and_changes_no_right_after(self) -> None:
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        grants = json.loads((aws_stack.PLATFORM.parent / "identity-platform/config/staff-grants.v1.json")
                            .read_text(encoding="utf-8"))["grants"]
        self.assertEqual(grants, [{"who": "owner", "role": "Admin"}])
        self.assertEqual(body("zitadel_user_grant.staff", zitadel)["lifecycle"][0]["ignore_changes"], ["${role_keys}"])
        # What the console's staff accounts screen works with: a user manager of the staff organization alone, whose key
        # the configuration writes and the staff task alone reads.
        self.assertEqual(body("zitadel_org_member.staff_rights", zitadel)["roles"], ["ORG_USER_MANAGER"])
        parameter = "${aws_ssm_parameter.identity_staff_rights.arn}"
        self.assertEqual(body("aws_ssm_parameter.identity_staff_rights")["type"], "SecureString")
        readers = sorted(address for address, value in blocks() if address.startswith("data.aws_iam_policy_document.")
                         and "aws_ssm_parameter.identity_staff_rights" in json.dumps(value))
        self.assertEqual(readers, ["data.aws_iam_policy_document.identity_config", "data.aws_iam_policy_document.staff_execution"])
        audit = "${aws_ssm_parameter.identity_audit_reader.arn}"
        self.assertEqual(statements("data.aws_iam_policy_document.staff_execution")["InjectTheStaffRights"]["resources"], [parameter, audit])

    def test_access_admits_only_its_zitadel_client(self) -> None:
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        app = body("zitadel_application_oidc.access", zitadel)
        self.assertEqual(app["redirect_uris"], ["${local.access.callback}"])
        self.assertIs(app["id_token_userinfo_assertion"], True)
        access = aws_stack.contract()["staff"]["access"]
        self.assertRegex(access["callback"], r"^https://[a-z0-9-]+\.cloudflareaccess\.com/cdn-cgi/access/callback$")
        self.assertIn({"name": "TF_VAR_access", "value": "${jsonencode(local.contract.staff.access)}"}, body("local.identity_config_inputs"))
        self.assertEqual(body("aws_secretsmanager_secret.access_client")["name"], "${local.contract.staff.access.client_secret}")
        # W130c: Zitadel's SES SMTP: the fixed layer's secret by name, to the config task only, and 587 out.
        self.assertIn({"name": "TF_VAR_smtp", "value": "${jsonencode(local.contract.identity.smtp)}"}, body("local.identity_config_inputs"))
        self.assertIn("${local.identity_smtp_secret}-*", body("local.identity_execution_secrets")["config"])
        egress = body("aws_vpc_security_group_egress_rule.identity_smtp")
        self.assertEqual((egress["from_port"], egress["to_port"]), ("${local.contract.identity.smtp.port}", "${local.contract.identity.smtp.port}"))
        # 2026-12-11: every task that runs a Zitadel which sends carries the one mail group, the config one-off
        # (its own Zitadel sends the test mail) as the service; the rule on the service's group alone stranded the test.
        self.assertEqual(egress["security_group_id"], "${aws_security_group.identity_mail.id}")
        infra = aws_stack.PLATFORM / "infra" / "aws"
        self.assertIn("security_groups  = [data.aws_security_group.tasks.id, aws_security_group.identity.id, aws_security_group.identity_mail.id]",
                      (infra / "identity.tf").read_text(encoding="utf-8"))
        self.assertIn('SECURITY_GROUP  = join(",", [data.aws_security_group.tasks.id, aws_security_group.identity_mail.id])',
                      (infra / "identity-config.tf").read_text(encoding="utf-8"))
        # W130c: the Cloudflare role (infra/aws-ci ReadTheAccessClient) is its one reader; the slot refuses the rest.
        only = statements("data.aws_iam_policy_document.access_client")["OnlyTheCloudflareRoleReads"]
        self.assertEqual((only["effect"], only["actions"], only["resources"]), ("Deny", ["secretsmanager:GetSecretValue"], ["*"]))
        self.assertEqual(only["condition"], [{"test": "ArnNotEquals", "variable": "aws:PrincipalArn", "values": [
            "arn:aws:iam::${local.contract.account.id}:role${local.contract.ci.path}${local.contract.ci.cloudflare.role}"]}])
        self.assertTrue(body("aws_secretsmanager_secret_policy.access_client")["block_public_policy"])
        store = body("aws_ecs_task_definition.identity_config")["container_definitions"]
        self.assertIn("tofu output -json access > /results/access.json", store)
        self.assertIn('--secret-id \\"$ACCESS_SECRET\\"', store)

    def test_the_load_test_s_machine_users_open_nothing_and_only_the_load_role_reads_their_clients(self) -> None:
        # Coordinator 2026-12-19 (round 2, slice B): fixed synthetic users in an organization of their own, declared
        # here because the management API stays off the edge; the permission separation holds on both sides.
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        users = body("zitadel_machine_user.load_test", zitadel)
        self.assertEqual((users["org_id"], users["with_secret"], users["count"]),
                         ("${zitadel_org.load_test.id}", True, "${local.load_test.clients}"))
        self.assertEqual(body("zitadel_org.load_test", zitadel)["name"], "${local.load_test.org}")
        # No grant, membership or role names them: a token of theirs opens no project and no organization.
        for address, value in aws_stack.blocks(zitadel):
            if address.startswith(("zitadel_user_grant.", "zitadel_org_member.", "zitadel_project_member.", "zitadel_instance_member.")):
                self.assertNotIn("load_test", json.dumps(value), address)
        # Nothing but the load clients' output reads them.
        self.assertFalse([address for address, value in aws_stack.blocks(zitadel) if "zitadel_machine_user.load_test" in json.dumps(value)])
        self.assertEqual((zitadel / "main.tf").read_text(encoding="utf-8").count("zitadel_machine_user.load_test"), 1)
        load = aws_stack.contract()["identity"]["load_test"]
        self.assertNotEqual(load["org"], aws_stack.contract()["identity"]["zitadel"]["org"])
        self.assertIn({"name": "TF_VAR_load_test", "value": "${jsonencode(local.contract.identity.load_test)}"}, body("local.identity_config_inputs"))
        # The slot: the config task writes it, the load task's role and the restore drill's sign-in read it, and the load role reads no other
        # identity secret.
        self.assertEqual(body("aws_secretsmanager_secret.identity_load_clients")["name"], "${local.identity.secrets.load_clients}")
        only = statements("data.aws_iam_policy_document.identity_load_clients")["OnlyTheLoadRoleAndTheRestoreDrillRead"]
        self.assertEqual((only["effect"], only["actions"], only["resources"]), ("Deny", ["secretsmanager:GetSecretValue"], ["*"]))
        self.assertEqual(only["condition"], [{"test": "ArnNotEquals", "variable": "aws:PrincipalArn", "values": [
            "arn:aws:iam::${local.contract.account.id}:role/${local.contract.checks.load.task_role}", "${aws_iam_role.restore_sign_in_execution.arn}"]}])
        self.assertTrue(body("aws_secretsmanager_secret_policy.identity_load_clients")["block_public_policy"])
        self.assertEqual(body("aws_iam_role.load")["name"], "${local.contract.checks.load.task_role}")
        self.assertNotIn("path", body("aws_iam_role.load"))
        load_reads = statements("data.aws_iam_policy_document.load")
        self.assertEqual(load_reads["ReadTheLoadClients"]["resources"], ["${aws_secretsmanager_secret.identity_load_clients.arn}"])
        # The login page flow's one other identity read: the sign-in probe's plain parameter (client ids and redirects).
        self.assertEqual((load_reads["ReadTheSignInApps"]["actions"], load_reads["ReadTheSignInApps"]["resources"]),
                         (["ssm:GetParameter"], ["${aws_ssm_parameter.identity_sign_in_probe.arn}"]))
        # The signed-in Gongzzang flow's: the load members' password alone, never the owner's temporary member's.
        self.assertEqual(load_reads["ReadTheLoadMembers"]["resources"], ['${aws_secretsmanager_secret.identity_synthetic["load_members"].arn}'])
        self.assertFalse([sid for sid, statement in load_reads.items() if sid not in ("ReadTheLoadClients", "ReadTheSignInApps", "ReadTheLoadMembers")
                          and any("identity" in resource for resource in statement.get("resources", []))])
        store = body("aws_ecs_task_definition.identity_config")["container_definitions"]
        self.assertIn("tofu output -json load_clients > /results/load.json", store)
        self.assertIn('--secret-id \\"$LOAD_SECRET\\"', store)

    def test_the_config_state_passphrase_is_written_once(self) -> None:
        # A new passphrase cannot read the state the old one encrypted.
        self.assertEqual(body("aws_secretsmanager_secret_version.identity_config")["secret_string_wo_version"], 1)

    def test_the_config_task_configures_its_own_zitadel_and_nothing_reaches_the_service_s(self) -> None:
        # The configuration runs before the service (identity-api reads its results at start), so it cannot call the
        # service's Zitadel: it runs one of its own on localhost, and its end stops it.
        definitions = body("aws_ecs_task_definition.identity_config")["container_definitions"]
        self.assertRegex(definitions, r'name\s*=\s*"zitadel"[^}]*essential\s*=\s*false[^}]*command\s*=\s*\["start"')
        self.assertIn('{ containerName = "zitadel", condition = "HEALTHY" }', definitions)
        self.assertIn({"name": "TF_VAR_zitadel_host", "value": "localhost"}, body("local.identity_config_inputs"))
        self.assertIn("identity_tokens.arn}:admin::", definitions)
        ingress = [address for address, value in blocks() if address.startswith("aws_vpc_security_group_ingress_rule.")
                   and "aws_security_group.identity" in json.dumps(value)]
        # Nothing comes in but the contract's callers' generated rule (identity-internal.tf): identity-api runs in the
        # staff plane's task, on its loopback (staff.tf).
        self.assertEqual(ingress, ["aws_vpc_security_group_ingress_rule.identity_internal"])

    def test_zitadel_inside_the_vpc_answers_the_contract_s_callers_alone(self) -> None:
        # Coordinator 2026-12-20 option A: a Cloud Map name, no Service Connect; the callers one list in the contract,
        # every rule made from it; the member API, and the console, which asks what each request's token stands for.
        internal = aws_stack.contract()["identity"]["internal"]
        self.assertEqual(internal["callers"], ["member_api", "staff"])
        console = body("aws_ecs_task_definition.staff")["container_definitions"]
        self.assertIn("DAWNEER_ZITADEL_INTERNAL_URL", console)
        self.assertEqual(body("aws_service_discovery_service.zitadel")["name"], "${local.identity_internal.name}")
        self.assertEqual(body("aws_ecs_service.identity")["service_registries"], [{"registry_arn": "${aws_service_discovery_service.zitadel.arn}"}])
        self.assertFalse([address for address, value in blocks() if "service_connect_configuration" in json.dumps(value)])
        for direction in ("ingress", "egress"):
            rule = body(f"aws_vpc_security_group_{direction}_rule.identity_internal")
            self.assertEqual(rule["for_each"], "${toset(local.identity_internal.callers)}")
            self.assertEqual((rule["from_port"], rule["to_port"]), ("${local.identity_service.zitadel_port}",) * 2)
        self.assertEqual(body("aws_vpc_security_group_ingress_rule.identity_internal")["referenced_security_group_id"],
                         "${local.identity_caller_groups[each.key]}")
        self.assertEqual(body("local.identity_caller_groups"), {"member_api": "${aws_security_group.member_api.id}", "staff": "${aws_security_group.staff.id}"})
        # The token: written by the configuration, read by the member API's execution role and refused to the rest.
        only = statements("data.aws_iam_policy_document.identity_member_link")["OnlyTheMemberApiReads"]
        self.assertEqual((only["effect"], only["actions"]), ("Deny", ["secretsmanager:GetSecretValue"]))
        self.assertIn("${local.contract.member_api.task.execution_role}", json.dumps(only["condition"]))
        self.assertIs(body("aws_secretsmanager_secret_policy.identity_member_link")["block_public_policy"], True)
        readers = sorted(address for address, value in blocks() if address.startswith("data.aws_iam_policy_document.")
                         and "aws_secretsmanager_secret.identity_member_link.arn" in json.dumps(value))
        self.assertEqual(readers, ["data.aws_iam_policy_document.identity_config", "data.aws_iam_policy_document.member_api_execution"])
        store = body("aws_ecs_task_definition.identity_config")["container_definitions"]
        self.assertIn("tofu output -json member_link > /results/member_link.json", store)
        self.assertIn('--secret-id \\"$MEMBER_LINK_SECRET\\"', store)
        # Renewal: a new period is the configuration's input, and a new configuration redeploys the member API.
        self.assertRegex(json.dumps(body("local.identity_config_inputs")), r"TF_VAR_tokens.*identity_token_period")
        service = body("aws_ecs_service.member_api")
        self.assertIs(service["force_new_deployment"], True)
        self.assertEqual(service["triggers"], {"configuration": "${local.identity_configuration}"})
        api = body("aws_ecs_task_definition.member_api")["container_definitions"]
        self.assertIn("identity_member_link.arn}:token::", api)
        self.assertIn("FOUNDATION_PLATFORM_MEMBER_API_ZITADEL_URL", api)

    def test_each_api_inside_the_vpc_answers_the_services_that_say_they_call_it_alone(self) -> None:
        # Each service says whom it calls once, in its own service.json; the ports, the roles that may ask for a token
        # and the member API's list of them come from there.
        root = aws_stack.STACK.parents[3]
        services = {"gongzzang-web": ("gongzzang_app", "products/gongzzang/apps/web"),
                    "listing-api": ("listing_api", "platforms/foundation-platform/services/foundation-listing-api"),
                    "member-api": ("member_api", "platforms/foundation-platform/services/foundation-member-api")}
        said = {key: json.loads((root / path / "service.json").read_text(encoding="utf-8"))["calls"] for key, path in services.values()}
        calls = {key: {called.replace("-", "_") for called in names if "." not in called} for key, names in said.items()}
        self.assertEqual(calls, {"gongzzang_app": {"member_api", "listing_api"}, "listing_api": {"member_api", "data_api"}, "member_api": {"data_api"}})
        ours = body("local.our_services")
        self.assertEqual({name: service["key"] for name, service in ours.items()}, {name: key for name, (key, _) in services.items()})
        for name, (_, path) in services.items():
            self.assertIn(f"{path.removeprefix('platforms/foundation-platform/')}/service.json", ours[name]["calls"])
        rule = body("aws_vpc_security_group_ingress_rule.internal")
        self.assertEqual((rule["for_each"], rule["security_group_id"], rule["referenced_security_group_id"]),
                         ("${local.internal_calls}", "${local.internal_groups[each.value.api]}", "${local.internal_groups[each.value.caller]}"))
        self.assertEqual((rule["from_port"], rule["to_port"]), ("${local.internal_apis[each.value.api].port}",) * 2)
        self.assertEqual(body("local.internal_groups"), {name: f"${{aws_security_group.{name.removesuffix('_app')}.id}}" for name in ("data_api", "gongzzang_app", "listing_api", "member_api")}
                         | {"runs": "${aws_security_group.tasks.id}", "identity": "${aws_security_group.identity.id}"})
        for api in ("data_api", "listing_api", "member_api"):
            # Nothing else comes in.
            self.assertFalse([address for address, value in blocks() if address.startswith("aws_vpc_security_group_ingress_rule.")
                              and value["security_group_id"] == f"${{aws_security_group.{api}.id}}"])
            self.assertEqual(json.dumps(body(f"aws_ecs_service.{api}")["service_registries"]).replace('\\"', '"'),
                             f'[{{"registry_arn": "${{aws_service_discovery_service.internal["{api}"].arn}}"}}]')
            settings = body("local.data_api_settings") if api == "data_api" else body(f"aws_ecs_task_definition.{api}")["container_definitions"]
            self.assertIn(f"0.0.0.0:${{local.{api}_service.api_port}}", settings)
        # Each caller asks by the private name, never through the public edge, which counts a task as one visitor.
        for caller, task in (("gongzzang_app", "gongzzang"), ("listing_api", "listing_api")):
            definitions = body(f"aws_ecs_task_definition.{task}")["container_definitions"]
            asked = {api for api in ("data_api", "listing_api", "member_api") if re.search(rf'local\.internal_urls\[\\*"{api}', definitions)}
            self.assertEqual(asked, {api for api in ("data_api", "listing_api", "member_api") if api in calls[caller]})
            self.assertNotIn("api_edge.hostname", definitions)
        # A Dagster run asks as `runs`, by the name its lane's environment carries.
        lanes = json.dumps([lane["environment"] for lane in aws_stack.contract()["collect"]["lanes"].values()])
        self.assertEqual({api for api in calls.keys() | {"data_api"} if f"#/{api}/internal/name" in lanes}, {"data_api"})
        self.assertIn('{ key = "runs", calls = ["data-api"] }', body("local.internal_calls"))

    def test_each_service_says_which_hosts_outside_the_vpc_it_asks(self) -> None:
        # The sign-in's keys, the public edge, and the providers its code names.
        root = aws_stack.STACK.parents[3]
        def read(path):
            return (root / path).read_text(encoding="utf-8")
        services = "platforms/foundation-platform/services"
        login = json.loads(read("platforms/identity-platform/config/identity-runtime-endpoints.contract.json"))["public_issuer"]["host"]
        edge = json.loads(read("platforms/foundation-platform/config/cdn-front-door.contract.json"))["fronts"]["api"]["public_hostname"]
        def named(service):
            return {host for path in (root / services / service / "src").rglob("*.rs")
                    for host in re.findall(r'(?:_URL: &str = |endpoint: format!\()"https://([a-z0-9.-]+)', path.read_text(encoding="utf-8"))}
        for path, hosts in ((f"{services}/foundation-member-api", {login} | named("foundation-member-api")),
                            (f"{services}/foundation-listing-api", {login, edge} | named("foundation-listing-api")),
                            ("products/gongzzang/apps/web", {login, edge})):
            outside = [called for called in json.loads(read(f"{path}/service.json"))["calls"] if "." in called]
            self.assertEqual(sorted(outside), sorted(hosts), path)

    def test_a_caller_shows_the_member_api_the_role_it_runs_as(self) -> None:
        # The role may ask AWS for a token for the member API alone, for as long as the callers ask (role_token.rs,
        # role-token.ts), and the member API is told whose tokens to take and who signs them.
        (statement,) = statements("data.aws_iam_policy_document.member_caller").values()
        self.assertEqual(statement["actions"], ["sts:GetWebIdentityToken"])
        self.assertEqual({(only["test"], only["variable"], *only["values"]) for only in statement["condition"]},
                         {("ForAllValues:StringEquals", "sts:IdentityTokenAudience", "member-api"), ("Null", "sts:IdentityTokenAudience", "false"),
                          ("NumericLessThanEquals", "sts:DurationSeconds", "300")})
        self.assertEqual(body("aws_iam_role_policy.member_caller")["for_each"], "${local.member_callers}")
        api = body("aws_ecs_task_definition.member_api")["container_definitions"]
        self.assertIn("for name, role in local.member_callers : name => role.arn", api)
        self.assertIn("data.aws_iam_outbound_web_identity_federation.account.issuer_identifier", api)
        for name in ("gongzzang", "listing_api"):
            self.assertEqual(body(f"aws_ecs_task_definition.{name}")["task_role_arn"], f"${{aws_iam_role.{name}.arn}}")

    def test_the_listing_api_s_old_secret_is_the_two_s_alone(self) -> None:
        api = body("aws_ecs_task_definition.member_api")["container_definitions"]
        listing = body("aws_ecs_task_definition.listing_api")["container_definitions"]
        self.assertEqual(body("aws_ssm_parameter.member_listing_caller")["type"], "SecureString")
        for holder in (api, listing):
            self.assertIn("aws_ssm_parameter.member_listing_caller.arn", holder)
        readers = sorted(address for address, value in blocks() if address.startswith("data.aws_iam_policy_document.")
                         and "aws_ssm_parameter.member_listing_caller" in json.dumps(value))
        self.assertEqual(readers, ["data.aws_iam_policy_document.listing_api_execution", "data.aws_iam_policy_document.member_api_execution"])

    def test_the_member_link_user_manages_the_members_organization_alone(self) -> None:
        # Condition 3 and 4: the members' organization's user manager, nothing more, so the staff's is out of its reach
        # (Zitadel scopes an org member's writes to its organization; link.rs refuses another organization's user too).
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        self.assertEqual(body("zitadel_machine_user.member_link", zitadel)["org_id"], "${zitadel_org.members.id}")
        member = body("zitadel_org_member.member_link", zitadel)
        self.assertEqual((member["org_id"], member["roles"]), ("${zitadel_org.members.id}", ["ORG_USER_MANAGER"]))
        token = body("zitadel_personal_access_token.member_link", zitadel)
        self.assertEqual((token["for_each"], token["expiration_date"]), ("${local.token_expires}", "${each.value}"))
        granted = sorted(address for address, value in blocks(zitadel)
                         if "zitadel_machine_user.member_link.id" in json.dumps(value))
        self.assertEqual(granted, ["zitadel_org_member.member_link", "zitadel_personal_access_token.member_link"])

    def test_the_member_sign_in_client_is_a_staff_side_login_client_the_member_api_alone_holds(self) -> None:
        # The members' own sign-in pages finish auth requests through the session API, which only an IAM_LOGIN_CLIENT
        # may call: an instance-wide role, so its token rides the member link secret alone, which only the member API
        # reads; its user lives in the administrators' organization, where no one's sign-in by name can find it.
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        self.assertEqual(body("zitadel_machine_user.member_sign_in", zitadel)["org_id"], "${zitadel_org.administrators.id}")
        self.assertEqual(body("zitadel_instance_member.member_sign_in", zitadel)["roles"], ["IAM_LOGIN_CLIENT"])
        output = json.dumps(aws_stack.stack(zitadel)["output"]["member_link"])
        self.assertIn("zitadel_personal_access_token.member_sign_in[local.token_current].token", output)
        self.assertIn("zitadel_application_oidc.member", output)
        api = body("aws_ecs_task_definition.member_api")["container_definitions"]
        self.assertIn("identity_member_link.arn}:sign_in_token::", api)
        self.assertIn("identity_member_link.arn}:sign_in_clients::", api)
        # The key Zitadel signs its word of its own pages by goes the same way, and nowhere else.
        self.assertIn("zitadel_action_target.hosted_sign_in.signing_key", output)
        self.assertEqual([name for name, value in aws_stack.stack(zitadel)["output"].items() if "signing_key" in json.dumps(value)], ["member_link"])
        self.assertIn("identity_member_link.arn}:hosted_sign_in_key::", api)

    def test_the_sign_in_routes_answer_gongzzang_s_web_alone(self) -> None:
        # The API edge is public: the member API's sign-in routes answer only the bearer the two tasks share, a secret
        # no other role reads, so no one checks a member's password past the web's per-address limits.
        only = statements("data.aws_iam_policy_document.member_sign_in_caller")["OnlyTheTwoTasksRead"]
        self.assertEqual(only["effect"], "Deny")
        self.assertIs(body("aws_secretsmanager_secret_policy.member_sign_in_caller")["block_public_policy"], True)
        readers = json.dumps(only["condition"])
        self.assertIn("local.member_api.task.execution_role", readers)
        self.assertIn("local.contract.gongzzang_app.task.execution_role", readers)
        member_api = body("aws_ecs_task_definition.member_api")["container_definitions"]
        self.assertIn("FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CALLER", member_api)
        gongzzang = body("aws_ecs_task_definition.gongzzang")["container_definitions"]
        self.assertIn("FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER", gongzzang)

    def test_the_tunnel_reaches_cloudflare_s_edge_from_the_identity_task_alone(self) -> None:
        # 2026-12-08: the tasks' group lets out 443 only; cloudflared's edge port is 7844 (QUIC, then HTTP/2) and the
        # first identity task's tunnel never connected.
        rule = body("aws_vpc_security_group_egress_rule.identity_tunnel")
        self.assertEqual(sorted(rule["for_each"].removeprefix("${toset(").removesuffix(")}").strip("[]").replace('"', "").split(", ")),
                         ["tcp", "udp"])
        self.assertEqual((rule["security_group_id"], rule["from_port"], rule["to_port"]),
                         ("${aws_security_group.identity.id}", "${local.tunnel_edge_port}", "${local.tunnel_edge_port}"))
        self.assertEqual(body("local.tunnel_edge_port"), 7844)
        self.assertIn("aws_security_group.identity.id", text("aws_ecs_service.identity"))
        tunnel = [address for address, value in blocks() if address.startswith("aws_vpc_security_group_egress_rule.")
                  and "local.tunnel_edge_port" in json.dumps(value)]
        # W130c: the staff task's, too, once it joins the console tunnel at the cutover (test_aws_staff_plane).
        # The data API task's and the listing API task's, each of which runs its own tunnel (data-api.tf;
        # listing-api.tf). Gongzzang's task, likewise (gongzzang.tf, owner decision 8).
        self.assertEqual(sorted(tunnel), ["aws_vpc_security_group_egress_rule.data_api_tunnel", "aws_vpc_security_group_egress_rule.gongzzang_tunnel",
                                  "aws_vpc_security_group_egress_rule.identity_tunnel",
                                  "aws_vpc_security_group_egress_rule.listing_api_tunnel", "aws_vpc_security_group_egress_rule.member_api_tunnel",
                                  "aws_vpc_security_group_egress_rule.staff_tunnel",
                                  # The same groups over IPv6 (test_aws_egress.py).
                                  "aws_vpc_security_group_egress_rule.tunnel_ipv6"])

    def test_the_service_never_carries_the_first_password_or_the_admin_token(self) -> None:
        self.assertNotIn("aws_ecs_task_definition.identity", reaching("aws_secretsmanager_secret.identity_owner"))
        service = text("aws_ecs_task_definition.identity")
        self.assertNotIn(":admin::", service)
        self.assertIn("identity_tokens.arn}:login::", service)
        self.assertNotIn("ZITADEL_FIRSTINSTANCE", service)
        self.assertIn("ZITADEL_FIRSTINSTANCE_ORG_HUMAN_PASSWORDCHANGEREQUIRED", text("aws_ecs_task_definition.identity_setup"))

    def test_every_listener_in_the_task_names_where_it_listens(self) -> None:
        # 2026-12-08: Fargate's HOSTNAME (the task's name) became Login V2's listen address, its localhost health check
        # was refused and the task never left PENDING. Each container that listens names its address or port itself.
        definitions = body("aws_ecs_task_definition.identity")["container_definitions"]

        def container(name: str, following: str | None) -> str:
            start = definitions.index(f'"{name}"')
            return definitions[start:definitions.index(f'"{following}"', start)] if following else definitions[start:]

        self.assertIn("local.zitadel_environment", container("zitadel", "login"))
        self.assertIn("ZITADEL_PORT", json.dumps(body("local.zitadel_environment")))
        self.assertRegex(container("login", "cloudflared"), r'\{ name = "HOSTNAME", value = "::" \}')
        self.assertRegex(container("cloudflared", None), r"environment\s*= local\.tunnel_environment")
        self.assertRegex(body("local.tunnel_metrics"), r"^127\.0\.0\.1:\d+$")

    def test_every_container_of_the_service_has_a_health_check_and_the_tunnel_s_asks_the_edge_connection(self) -> None:
        # 2026-12-08: cloudflared had no health check, so the service stood 1/1 for hours while the tunnel could not
        # reach Cloudflare's edge. Every essential container is checked; the apply waits for the service's steady state.
        definitions = body("aws_ecs_task_definition.identity")["container_definitions"]
        names = re.findall(r'^      name\s+= "([a-z-]+)"', definitions, re.MULTILINE)
        self.assertEqual(names, ["hosted-sign-in", "zitadel", "login", "sign-in-proof", "cloudflared"])
        for index, name in enumerate(names):
            start = definitions.index(f'"{name}"')
            end = definitions.index(f'"{names[index + 1]}"', start) if index + 1 < len(names) else len(definitions)
            # The sign-in proof runs once and exits (the next test); every container that keeps running is checked, Zitadel by
            # the login's question, which is asked of both.
            self.assertEqual("healthCheck" in definitions[start:end], name in ("hosted-sign-in", "login", "cloudflared"), name)

    def test_zitadel_calls_no_private_address_but_the_one_beside_it(self) -> None:
        # Zitadel's own default list (v4.23.2 cmd/defaults.yaml HTTPClient.DenyList), less one address of the task itself.
        default = ["0.0.0.0/8", "10.0.0.0/8", "100.64.0.0/10", "127.0.0.0/8", "169.254.0.0/16", "172.16.0.0/12", "192.168.0.0/16",
                   "198.18.0.0/15", "::/128", "::1/128", "fc00::/7", "fe80::/10"]
        hosted = aws_stack.contract()["identity"]["hosted_sign_in"]
        name, *denied = hosted["denied"]
        self.assertEqual(name, "localhost")
        networks = {version: [network for network in map(ipaddress.ip_network, [*denied, hosted["address"]] if version == "ours" else default)]
                    for version in ("ours", "default")}
        for family in (4, 6):
            ours, all_of_them = (list(ipaddress.collapse_addresses(network for network in networks[which] if network.version == family))
                                 for which in ("ours", "default"))
            self.assertEqual(ours, all_of_them)
        beside = ipaddress.ip_address(hosted["address"])
        self.assertFalse([network for network in map(ipaddress.ip_network, denied) if network.version == 4 and beside in network])
        self.assertIn('join(\\",\\", local.identity.hosted_sign_in.denied)', json.dumps(body("local.zitadel_environment")))
        # It listens there alone, passes one path to the member service's private name, and that port alone is open to it.
        config = (aws_stack.STACK / "hosted-sign-in.caddy").read_text(encoding="utf-8")
        self.assertIn("bind {$ADDRESS}", config)
        self.assertEqual(re.findall(r"^\thandle (\S+) \{", config, re.MULTILINE), ["/internal/hosted-sign-in", "/healthz"])
        self.assertEqual(config.count("\treverse_proxy "), 1)
        self.assertIn('"MEMBER_API", value = local.internal_urls["member_api"]', body("aws_ecs_task_definition.identity")["container_definitions"])
        self.assertIn('key = "identity", calls = ["member-api"]', (aws_stack.STACK / "internal-apis.tf").read_text(encoding="utf-8"))

    def test_only_the_service_takes_its_small_size(self) -> None:
        # A one-off starts a Zitadel of its own inside its health check's patience, so it does not shrink with the service.
        for name in ("identity_setup", "identity_config", "member_import", "privacy_erase", "restore_sign_in"):
            self.assertEqual(body(f"aws_ecs_task_definition.{name}")["cpu"], "${local.identity_service.one_off_size.cpu}", name)
        self.assertEqual(body("aws_ecs_task_definition.identity")["cpu"], "${local.identity_service.size.cpu}")

    def test_a_database_that_is_away_for_a_moment_replaces_no_copy(self) -> None:
        definitions = body("aws_ecs_task_definition.identity")["container_definitions"]
        login = definitions[definitions.index('name      = "login"'):definitions.index('"sign-in-proof"')]
        self.assertIn('command = local.health_commands["login"], interval = 20, timeout = 10, startPeriod = 120, retries = 9', login)

    def test_a_copy_answers_for_as_long_as_its_private_name_is_held(self) -> None:
        # Login stops before Zitadel (dependsOn), which answers nothing new once it is asked to stop; so Login stays.
        definitions = body("aws_ecs_task_definition.identity")["container_definitions"]
        login = definitions[definitions.index('name      = "login"'):definitions.index('"sign-in-proof"')]
        self.assertIn('dependsOn       = [{ containerName = "zitadel", condition = "START" }]', login)
        self.assertIn('{ name = "NEXT_MANUAL_SIG_HANDLE", value = "true" }', login)
        self.assertIn("process.on('SIGTERM',()=>setTimeout(process.exit,${local.still_asked_seconds * 1000}))", login)
        names = [(address, service["dns_config"]) for address, service in blocks() if address.startswith("aws_service_discovery_service.")]
        self.assertEqual(len(names), 3)
        for address, dns in names:
            self.assertEqual(dns[0]["dns_records"][0]["ttl"], "${local.internal_names.held_seconds}", address)

    def test_a_health_check_asks_the_port_its_service_listens_on(self) -> None:
        contract = aws_stack.contract()
        checks, web, login = contract["ecs"]["health_checks"], contract["gongzzang_app"]["service"], contract["identity"]["service"]
        self.assertIn(f"/127.0.0.1/{web['web_port']} ", checks["gongzzang-web"][-1])
        self.assertIn(f"/127.0.0.1/{contract['staff']['service']['console_port']} ", checks["console"][-1])
        self.assertIn(f"/127.0.0.1/{contract['listing_api']['service']['api_port']} ", checks["listing-api"][-1])
        self.assertEqual(f"http://localhost:{login['login_port']}{login['login_path']}/ready", checks["login"][-1])

    def test_a_copy_takes_traffic_only_after_its_own_sign_in_walked(self) -> None:
        # 2026-12-21 (owner: the sign-in must never break): cloudflared joined the tunnel as soon as Login answered its
        # health check, so a copy whose sign-in failed took members' traffic. It now waits for the proof's exit 0, and
        # a proof that fails stops the task, so the circuit breaker keeps the last definition that came up.
        definitions = body("aws_ecs_task_definition.identity")["container_definitions"]
        proof = definitions[definitions.index('"sign-in-proof"'):definitions.index('name      = "cloudflared"')]
        tunnel = definitions[definitions.index('name      = "cloudflared"'):]
        self.assertIn('dependsOn = [{ containerName = "sign-in-proof", condition = "SUCCESS" }, { containerName = "login", condition = "HEALTHY" }]', tunnel)
        self.assertIn("essential  = false", proof)
        self.assertIn('dependsOn        = [{ containerName = "login", condition = "HEALTHY" }]', proof)
        self.assertIn('valueFrom = aws_ssm_parameter.identity_sign_in_probe.arn', proof)
        self.assertIn('command    = ["-e", local.identity_sign_in_walk]', proof)
        walk = body("local.identity_sign_in_walk")
        # The edge probe's walk (edge-probe/handler.py sign_in): its PKCE example, its redirects, an empty list fails.
        self.assertIn("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", walk)
        self.assertIn("[302, 303].includes(status)", walk)
        self.assertIn("process.exit(1)", walk)
        self.assertIn("no web app to walk", walk)
        # A member app's login base off the issuer is held as the edge probe holds it: Zitadel sends the browser there.
        # The walk refused it and every new copy stopped, so a forced rollout rolled back (aws-apply 50833661457).
        self.assertIn('if (login && new URL(login).host !== issuer) {', walk)
        self.assertIn('location.startsWith(login + "/login?")', walk)
        self.assertLess(walk.index("new URL(login).host !== issuer"), walk.index("let url = onIssuer(location);"))
        breaker = body("aws_ecs_service.identity")["deployment_circuit_breaker"]
        self.assertEqual(breaker, [{"enable": "${local.deployment_circuit_breaker.enable}", "rollback": "${local.deployment_circuit_breaker.rollback}"}])
        policy = (aws_stack.PLATFORM / "infra" / "aws" / "identity.tf").read_text(encoding="utf-8")
        execution = policy.split('data "aws_iam_policy_document" "identity_execution"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn('for_each = each.key == "service" ? [aws_ssm_parameter.identity_sign_in_probe.arn] : []', execution)
        self.assertIn('actions   = ["ssm:GetParameters"]', execution)
        tunnel = definitions[definitions.index('"cloudflared"'):]
        self.assertIn('command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", local.tunnel_metrics, "ready"]', tunnel)
        self.assertIs(body("aws_ecs_service.identity")["wait_for_steady_state"], True)

    def test_identity_api_checks_the_configured_project_and_its_url_carries_no_password(self) -> None:
        # identity-api runs in the staff plane's task (staff.tf).
        definitions = body("aws_ecs_task_definition.staff")["container_definitions"]
        api = definitions[definitions.index('name      = "identity"'):definitions.index('name      = "api"')]
        self.assertIn('{ name = "IDENTITY_API_AUDIENCE", valueFrom = "${aws_secretsmanager_secret.identity_results.arn}:project_id::" }', api)
        self.assertIn('{ name = "PGPASSWORD", valueFrom = "${aws_secretsmanager_secret.identity_database.arn}:api::" }', api)
        url = api[api.index("IDENTITY_DATABASE_URL"):].split("value = ", 1)[1].split(" }", 1)[0]
        self.assertRegex(url, r'^"postgres://\$\{local\.identity\.database\.api\}@[^:@/]+\}:\$\{[^}]+\}/\$\{local\.identity\.database\.name\}\?sslmode=verify-full&sslrootcert=\$\{module\.database_trust\.file\}"$')
        self.assertIn("aws_secretsmanager_secret.identity_results.arn", json.dumps(body("data.aws_iam_policy_document.staff_execution")))
        self.assertNotIn("aws_secretsmanager_secret.identity_results.arn", json.dumps(body("local.identity_execution_secrets")["service"]))
        # The results exist before the task starts: the service waits for the configuration that writes them.
        self.assertIn("${terraform_data.identity_config}", body("aws_ecs_service.identity")["depends_on"])

    def test_the_tunnel_token_is_the_edge_stacks_secret(self) -> None:
        self.assertEqual(body("data.aws_secretsmanager_secret.identity_tunnel")["name"], "${local.identity.tunnel_secret}")
        self.assertIn("data.aws_secretsmanager_secret.identity_tunnel.arn", references(body("aws_ecs_task_definition.identity")))

    def test_nothing_runs_before_the_identity_image(self) -> None:
        for address in RUNNING:
            self.assertIn("local.identity_runs", references(body(address)), address)
        self.assertEqual(body("local.identity_runs"), "${var.identity_image != null}")
        # The release that made the image also mirrored every image the task runs.
        pins = [pin.split("@")[0] for pin in body("local.zitadel_pins").values()]
        self.assertEqual(len(pins), 2)
        for image in (*pins, *aws_stack.contract()["identity"]["sidecar_images"].values()):
            self.assertIn(image, aws_stack.contract()["images"]["mirrors"], image)

    def test_the_service_moves_after_setup_the_migrations_and_the_configuration(self) -> None:
        depends = body("aws_ecs_service.identity")["depends_on"]
        for step in ("${terraform_data.identity_setup}", "${terraform_data.identity_migrate}", "${terraform_data.identity_config}"):
            self.assertIn(step, depends)
        # The configuration needs the instance the setup made, never the service; a new run restarts the service.
        self.assertIn("${terraform_data.identity_setup}", body("terraform_data.identity_config")["depends_on"])
        self.assertNotIn("terraform_data.identity_config", reaching("aws_ecs_service.identity"))
        # The configuration's inputs, known when the plan is made: a replaced run's id is not, and the ECS service's
        # triggers then fail the apply (aws-apply 48452889641, 2026-12-10). The staff service reads the same results.
        for service in ("aws_ecs_service.identity", "aws_ecs_service.staff"):
            self.assertEqual(body(service)["triggers"]["configuration"], "${local.identity_configuration}", service)
        self.assertEqual(body("local.identity_configuration"), "${sha256(jsonencode(local.identity_config_inputs))}")
        self.assertIn("local.identity_config_inputs", references(body("aws_ecs_task_definition.identity_config")))
        self.assertEqual([step["name"] for step in body("local.identity_migrate_steps")], ["open", "migrate", "grants", "finalize"])

    def test_every_security_group_description_is_one_ec2_accepts(self) -> None:
        # 2026-12-09: the identity group's description said "Cloudflare's"; EC2 refuses an apostrophe there
        # (InvalidParameterValue) and the platform apply failed. EC2's set for groups and rules: letters, digits,
        # spaces and ._-:/()#,@[]+=&;{}!$*, under 256 characters.
        allowed = re.compile(r"^[a-zA-Z0-9 ._\-:/()#,@\[\]+=&;{}!$*]{0,255}$")
        kinds = ("aws_security_group.", "aws_vpc_security_group_ingress_rule.", "aws_vpc_security_group_egress_rule.")
        described = [(address, value["description"]) for address, value in blocks()
                     if address.startswith(kinds) and isinstance(value.get("description"), str)]
        self.assertTrue(described)
        for address, description in described:
            self.assertRegex(re.sub(r"\$\{[^}]*\}", "", description), allowed, address)

    def test_the_config_stack_s_lock_holds_exactly_the_providers_it_requires(self) -> None:
        # 2026-12-09: the lock still held hashicorp/aws, which the config no longer requires; the config task's
        # `tofu init -lockfile=readonly` refused it ("Provider dependency changes detected") and the apply failed.
        directory = aws_stack.STACK.parent / "identity-zitadel"
        main = (directory / "main.tf").read_text(encoding="utf-8")
        block = re.search(r"required_providers \{(.*?)\n  \}", main, re.DOTALL).group(1)
        required = {f"registry.opentofu.org/{source}": version for source, version in
                    re.findall(r'source\s*=\s*"([^"]+)"\s*\n\s*version\s*=\s*"([^"]+)"', block)}
        lock = (directory / ".terraform.lock.hcl").read_text(encoding="utf-8")
        locked = dict(re.findall(r'^provider "([^"]+)" \{\n\s*version\s*=\s*"([^"]+)"', lock, re.MULTILINE))
        self.assertTrue(required)
        self.assertEqual(locked, required)




class TheConsoleSignIn(unittest.TestCase):
    """W130c (2026-12-11): every check stopped before the login page while sign-in died after authorize. Each service
    update walks the console app's authorize at the public issuer into the issuer's own Login V2 page, fail closed."""

    def test_the_sign_in_is_walked_into_the_issuers_login_page(self) -> None:
        main = (aws_stack.PLATFORM / "infra" / "identity-zitadel" / "main.tf").read_text(encoding="utf-8")
        self.assertNotIn("zitadel_instance_trusted_domain", main)
        proof = main.split('resource "terraform_data" "console_sign_in_proof"', 1)[1].split("\n}\n", 1)[0]
        # Every web app's sign-in: the staff consoles' and the member apps'.
        self.assertIn("for_each         = merge(zitadel_application_oidc.console, zitadel_application_oidc.member)", proof)
        self.assertIn("plantimestamp()", proof)
        self.assertIn('https://$ISSUER/oauth/v2/authorize?response_type=code&scope=openid&client_id=$CLIENT&redirect_uri=$REDIRECT', proof)
        self.assertIn("location: (/[^/]|https://$ISSUER/)[^ ]*authRequest=", proof)
        self.assertIn("exit 1", proof)
        # A member app is sent to the product's own pages (login_version), staff apps to the issuer's Login V2.
        self.assertIn('grep -q -i -F "location: $LOGIN/login?authRequest="', proof)
        self.assertIn("LOGIN = one(one(each.value.login_version).login_v2).base_uri", proof)

    def test_no_app_is_left_on_login_v1_when_the_instance_stops_forcing_v2(self) -> None:
        # Owner 2026-12-21: every app names Login V2 (the console's built-in app through the API, read back) before the
        # instance feature is lifted, and the member app's base is the product's own pages.
        main = (aws_stack.PLATFORM / "infra" / "identity-zitadel" / "main.tf").read_text(encoding="utf-8")
        for app in ("console", "member", "access"):
            block = main.split(f'resource "zitadel_application_oidc" "{app}"', 1)[1].split("\n}\n", 1)[0]
            self.assertIn("login_v2 {", block, app)
            self.assertIn("base_uri = ", block, app)
        features = main.split('resource "zitadel_instance_features" "login"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn("required = false", features)
        self.assertIn("terraform_data.console_app_login_v2", features)
        console = main.split('resource "terraform_data" "console_app_login_v2"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn("AppService/GetApplication", console)
        self.assertIn("exit 1", console)
        # The name Zitadel gives its Console app (command/instance.go); "Console" alone found none (aws-apply 50797894568).
        self.assertIn('\\"name\\":\\"Management Console\\"', console)
        # The read-back is a field read, retried while Zitadel's projection catches up; a string match on the whole
        # answer failed after a good update (aws-apply 50806250887). The image carries jq for it.
        self.assertIn("jq -c '.app.oidcConfig.loginVersion // {}'", console)
        self.assertIn("for try in", console)
        self.assertNotIn("grep", console)
        # Read before writing: Zitadel answers an update that changes nothing with 400 (aws-apply 50824355119).
        self.assertLess(console.index("settled && {"), console.index("AppService/UpdateApplication"))
        # Zitadel adds a new name's Console URIs and keeps the old name's: only the issuer's stay, never none.
        self.assertIn(r'select(startswith(\$own))', console)
        self.assertIn('[ "$redirect" != "[]" ] || {', console)
        self.assertIn('redirectUris: $redirect, postLogoutRedirectUris: $post', console)
        image = (aws_stack.PLATFORM / "infra" / "identity-zitadel" / "Dockerfile").read_text(encoding="utf-8")
        self.assertIn("apk add --no-cache curl jq", image)

    def test_the_walk_runs_after_the_service_update_never_before_it(self) -> None:
        """2026-12-21: a pool of 5 hung every login; the walk ran inside the configuration, before the service took
        the definition that raised it, so the broken service kept its own fix out. The configuration leaves the walk
        out; a run of the same definition after the service's update applies only the walk and stores nothing."""
        infra = aws_stack.PLATFORM / "infra" / "aws"
        config = (infra / "identity-config.tf").read_text(encoding="utf-8")
        self.assertIn("tofu plan -input=false -no-color -out=/tmp/plan -exclude=terraform_data.console_sign_in_proof;", config)
        self.assertIn("tofu apply -input=false -no-color /tmp/plan;", config)
        self.assertIn('if [ \\"$PROOF_ONLY\\" = 1 ]; then tofu apply -input=false -no-color -auto-approve -target=terraform_data.console_sign_in_proof; exit 0; fi;', config)
        self.assertEqual(config.count('{ name = "PROOF_ONLY", value = "0" }'), 2)
        service = (infra / "identity.tf").read_text(encoding="utf-8")
        proof = service.split('resource "terraform_data" "identity_sign_in_proof"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn("depends_on = [aws_ecs_service.identity]", proof)
        self.assertIn("aws_ecs_service.identity.task_definition", proof)
        self.assertIn('for name in ["apply", "store"] : { name = name, environment = [{ name = "PROOF_ONLY", value = "1" }] }', proof)
        self.assertIn("aws_ecs_task_definition.identity_config.family", proof)

    @unittest.skipUnless(shutil.which("jq"), "needs jq, which the CI runner and the image have")
    def test_a_plan_that_deletes_an_organization_or_a_project_or_cannot_be_read_is_not_applied(self) -> None:
        config = (aws_stack.PLATFORM / "infra" / "aws" / "identity-config.tf").read_text(encoding="utf-8")
        self.assertLess(config.index("jq -e '"), config.index("tofu apply -input=false -no-color /tmp/plan;"))
        program = config.split("jq -e '", 1)[1].split("' /tmp/plan.json", 1)[0].replace('\\"', '"')

        def passes(plan: str) -> bool:
            return subprocess.run(["jq", "-e", program], input=plan, capture_output=True, text=True, check=False).returncode == 0

        def plan(kind: str, *actions: str) -> str:
            return json.dumps({"resource_changes": [{"address": f"{kind}.x", "type": kind, "change": {"actions": list(actions)}}]})

        self.assertTrue(passes(plan("zitadel_org", "update")))
        self.assertTrue(passes(plan("zitadel_machine_user", "delete")))
        self.assertFalse(passes(plan("zitadel_org", "delete")))
        self.assertFalse(passes(plan("zitadel_project", "delete", "create")))
        self.assertFalse(passes(""))
        self.assertFalse(passes("{}"))

    def test_a_failed_walk_puts_the_service_back_and_one_that_did_not_run_does_not(self) -> None:
        """A walk that failed (pre-deploy.sh answers 2) leaves the service on what it ran before; ECS rolls back only a
        deployment that has not completed, and the walk runs after it completed."""
        service = (aws_stack.PLATFORM / "infra" / "aws" / "identity.tf").read_text(encoding="utf-8")
        proof = service.split('resource "terraform_data" "identity_sign_in_proof"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn('interpreter = ["bash", "-c"]', proof)
        self.assertIn('if [ \\"$walk\\" = 2 ]; then python3 \\"${path.module}/../../../../scripts/deploy/service_back.py\\" --since \\"$APPLY_BEGAN\\" \\"$SERVICE\\"; fi; exit \\"$walk\\";', proof)
        self.assertIn("SERVICE         = aws_ecs_service.identity.name", proof)


class TheSmtpTestMail(unittest.TestCase):
    """W130c (identity config :9, 2026-12-10): TestEmailProviderSMTPById answered 501 in Zitadel v4.21.0 and the
    failure was swallowed (the task exited 0). The test mail goes by the implemented call and its failure fails."""

    def test_the_test_mail_uses_the_implemented_call_and_never_swallows_its_failure(self) -> None:
        main = (aws_stack.PLATFORM / "infra" / "identity-zitadel" / "main.tf").read_text(encoding="utf-8")
        block = main.split('resource "terraform_data" "smtp_test"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn('smtp_test_path = "admin/v1/smtp/${zitadel_email_provider_smtp.ses.id}/_test"', main)
        self.assertNotIn("email/smtp", block)
        self.assertIn("&& echo 'identity config: SMTP test mail sent to the owner'", block)
        self.assertNotIn("if wget", block)
        self.assertNotIn("; else", block)
        # A change of the call sends the test again.
        self.assertIn('"admin/v1/smtp/{id}/_test"]', block)


if __name__ == "__main__":
    unittest.main()

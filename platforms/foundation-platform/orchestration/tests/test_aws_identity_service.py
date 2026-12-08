"""Identity on AWS (infra/aws identity.tf; owner 2026-12-08 D2: a fresh Zitadel v4): the master key never changes, the
first tokens are written by the setup task alone, the owner's first password and the admin token never reach the
service, and nothing runs before the release's identity image (whose record mirrored Zitadel's images)."""

import json
import unittest

import aws_stack
from aws_stack import blocks, body, reaching, references, statements

RUNNING = ("aws_ecs_task_definition.identity_setup", "aws_ecs_task_definition.identity_migrate",
           "aws_ecs_task_definition.identity", "aws_ecs_service.identity", "terraform_data.identity_setup",
           "terraform_data.identity_migrate", "aws_iam_role.identity_setup", "aws_iam_role.identity_service")


def text(address: str) -> str:
    return json.dumps(body(address))


class IdentityOnAws(unittest.TestCase):
    def test_the_master_key_is_written_once_and_moves_nothing(self) -> None:
        self.assertEqual(body("aws_secretsmanager_secret_version.identity_masterkey")["secret_string_wo_version"], 1)
        for address in ("aws_ecs_service.identity", "terraform_data.identity_setup", "terraform_data.database_bootstrap"):
            self.assertFalse([name for name in references(body(address)) if "identity_masterkey" in name], address)

    def test_only_the_setup_task_writes_a_secret_and_only_the_tokens(self) -> None:
        self.assertEqual(statements("data.aws_iam_policy_document.identity_setup"), {"StoreTheFirstTokens": {
            "sid": "StoreTheFirstTokens", "actions": ["secretsmanager:PutSecretValue"],
            "resources": ["${aws_secretsmanager_secret.identity_tokens.arn}"]}})
        writers = [address for address, value in blocks() if "secretsmanager:PutSecretValue" in json.dumps(value)]
        self.assertEqual(writers, ["data.aws_iam_policy_document.identity_setup"])
        self.assertNotIn("aws_secretsmanager_secret_version.identity_tokens", dict(blocks()))

    def test_the_service_never_carries_the_first_password_or_the_admin_token(self) -> None:
        self.assertNotIn("aws_ecs_task_definition.identity", reaching("aws_secretsmanager_secret.identity_owner"))
        service = text("aws_ecs_task_definition.identity")
        self.assertNotIn(":admin::", service)
        self.assertIn("identity_tokens.arn}:login::", service)
        self.assertNotIn("ZITADEL_FIRSTINSTANCE", service)
        self.assertIn("ZITADEL_FIRSTINSTANCE_ORG_HUMAN_PASSWORDCHANGEREQUIRED", text("aws_ecs_task_definition.identity_setup"))

    def test_login_v2_listens_where_its_health_check_asks(self) -> None:
        # Fargate's HOSTNAME is the task's name; Login V2 (Next.js) listens on HOSTNAME, its check asks localhost.
        definitions = body("aws_ecs_task_definition.identity")["container_definitions"]
        login = definitions[definitions.index('"login"'):definitions.index('"cloudflared"')]
        self.assertRegex(login, r'\{ name = "HOSTNAME", value = "::" \}')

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

    def test_the_service_moves_after_setup_and_the_migrations(self) -> None:
        depends = body("aws_ecs_service.identity")["depends_on"]
        for step in ("${terraform_data.identity_setup}", "${terraform_data.identity_migrate}"):
            self.assertIn(step, depends)
        for step in ("terraform_data.identity_setup", "terraform_data.identity_migrate"):
            self.assertIn("${terraform_data.database_bootstrap}", body(step)["depends_on"])
        self.assertEqual([step["name"] for step in body("local.identity_migrate_steps")], ["open", "migrate", "grants", "finalize"])


if __name__ == "__main__":
    unittest.main()

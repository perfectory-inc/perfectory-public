"""The owner's password's move to the AWS Zitadel (W130c, root ADR-0644 2026-12-10 addendum 2), its last step (W130d,
coordinator 2026-12-11): the move's KMS key goes only after the owner signed in on AWS. The gate (owner_password.py
signed-in) fails closed without the owner's password check event; the step that runs it schedules the key's deletion
only after it (infra/aws/owner-password.tf), and OpenTofu forgets the key rather than destroying it in the plan."""

import io
import json
import pathlib
import sys
import unittest
import urllib.error

from aws_stack import blocks, body

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import collect_lane  # noqa: E402
import owner_password  # noqa: E402

STACK_FILE = PLATFORM / "infra" / "aws" / "owner-password.tf"
ENV = {"ZITADEL_URL": "http://localhost:8080", "ISSUER_HOST": "id.example.test", "ADMIN_TOKEN": "admin-token",
       "OWNER_SUBJECT": "9999999999"}


class Events:
    def __init__(self, events, status=200):
        self.events, self.status, self.requests = events, status, []

    def __call__(self, request, timeout):
        self.requests.append(request)
        if self.status != 200:
            raise urllib.error.HTTPError(request.full_url, self.status, "refused", {}, io.BytesIO(b""))
        return io.BytesIO(json.dumps({"events": self.events}).encode())


class TheSignInGate(unittest.TestCase):
    def ask(self, events, status=200, subject=ENV["OWNER_SUBJECT"]):
        zitadel = Events(events, status)
        return owner_password.signed_in(ENV["ZITADEL_URL"], ENV["ISSUER_HOST"], ENV["ADMIN_TOKEN"], subject, zitadel), zitadel

    def test_the_owner_s_newest_password_check_is_the_answer(self):
        at, zitadel = self.ask([{"type": {"type": owner_password.SIGNED_IN}, "creationDate": "2026-12-11T01:02:03Z"}])
        self.assertEqual(at, "2026-12-11T01:02:03Z")
        [request] = zitadel.requests
        self.assertTrue(request.full_url.endswith("/admin/v1/events/_search"))
        self.assertEqual(json.loads(request.data), {"aggregateId": ENV["OWNER_SUBJECT"], "eventTypes": [owner_password.SIGNED_IN],
                                                    "limit": 1, "asc": False})
        self.assertEqual(request.get_header("Host"), ENV["ISSUER_HOST"])

    def test_no_event_another_event_or_a_refusal_fails_closed(self):
        for events, status in (([], 200), ([{"type": {"type": "user.human.password.check.failed"}}], 200), ([], 403)):
            with self.assertRaises(collect_lane.RunFailed):
                self.ask(events, status)

    def test_a_malformed_subject_asks_nothing(self):
        zitadel = Events([])
        with self.assertRaises(collect_lane.RunFailed):
            owner_password.signed_in(ENV["ZITADEL_URL"], ENV["ISSUER_HOST"], ENV["ADMIN_TOKEN"], "not-an-id", zitadel)
        self.assertEqual(zitadel.requests, [])


class TheKeyGoesAfterTheGate(unittest.TestCase):
    def test_the_key_and_its_alias_are_forgotten_not_destroyed_by_the_plan(self):
        text = STACK_FILE.read_text(encoding="utf-8")
        for address in ("aws_kms_key.owner_password", "aws_kms_alias.owner_password"):
            self.assertIn(f"removed {{\n  from = {address}\n  lifecycle {{\n    destroy = false\n  }}\n}}", text, address)
        self.assertFalse([address for address, _ in blocks() if address.startswith(("aws_kms_key.owner_password",
                                                                                    "aws_kms_alias.owner_password"))])

    def test_the_deletion_is_scheduled_only_after_the_gate_exits_0(self):
        [step] = body("terraform_data.owner_password")["provisioner"]["local-exec"]
        command = step["command"]
        self.assertTrue(command.lstrip().startswith("set -euo pipefail"), command)
        gate, schedule, alias = (command.index("/pre-deploy.sh"), command.index("aws kms schedule-key-deletion"),
                                 command.index("aws kms delete-alias"))
        self.assertLess(gate, schedule)
        self.assertLess(schedule, alias)
        self.assertIn("--pending-window-in-days 7", command)

    def test_the_task_runs_its_own_zitadel_and_asks_with_the_admin_token_and_the_owner_s_id(self):
        definitions = body("aws_ecs_task_definition.owner_password")["container_definitions"]
        self.assertIn('{ containerName = "zitadel", condition = "HEALTHY" }', definitions)
        self.assertIn("identity_tokens.arn}:admin::", definitions)
        self.assertIn("identity_results.arn}:owner_subject::", definitions)
        self.assertIn('["python", "orchestration/dagster/aws/owner_password.py", "signed-in"]', definitions)
        # The gate needs no AWS call of its own: no task role.
        self.assertNotIn("task_role_arn", body("aws_ecs_task_definition.owner_password"))

    def test_the_move_s_set_path_is_gone(self):
        for path in ("scripts/ops/owner-password-export.sh", "config/owner-password-move.contract.json"):
            self.assertFalse((PLATFORM / path).exists(), path)
        self.assertNotIn("owner-password", (PLATFORM / "scripts" / "ops" / "bronze-ledger-export.sh").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()

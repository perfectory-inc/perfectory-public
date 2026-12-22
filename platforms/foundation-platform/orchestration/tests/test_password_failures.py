"""Wrong passwords counted once: by account and Korean day, without a name (infra/aws/password-failures.tf)."""

import contextlib
import io
import json
import unittest

from aws_stack import body

from foundation_dagster import password_failures  # noqa: E402


class TheCount(unittest.TestCase):
    def test_wrong_passwords_by_account_and_korean_day_without_a_name(self):
        people = [{"userId": "2", "username": "someone", "details": {"creationDate": "2026-12-02T00:00:00Z"}},
                  {"userId": "1", "username": "break-glass", "details": {"creationDate": "2026-12-01T00:00:00Z"}}]
        events = {"user.human.password.check.failed": [("2", "2026-12-10T14:59:59.1Z"), ("2", "2026-12-10T15:00:00Z"),
                                                       ("8", "2026-12-10T01:00:00Z"), ("9", "2026-12-10T02:00:00Z")],
                  "user.human.invite.code.sent": [("2", "2026-12-10T01:00:00Z")]}

        def answer(request, timeout):
            path, sent = request.full_url.split("8080", 1)[1], json.loads(request.data or b"{}")
            found = events.get((sent.get("eventTypes") or [""])[0], [])
            reply = {"/management/v1/orgs/me": {"org": {"id": "77"}}, "/v2/users": {"result": people}, "/admin/v1/events/_search": {
                "events": [{"aggregate": {"id": who}, "creationDate": at} for who, at in found]}}[path]
            return io.BytesIO(json.dumps(reply).encode())

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            password_failures.count("http://localhost:8080", "id.example.test", "token", "break-glass", answer)
        self.assertEqual([line.removeprefix("password failures: ") for line in out.getvalue().splitlines()], [
            "2026-12-10 not staff: 2 wrong, 0 right, 0 invitations, 0 reset mails, 2 accounts",
            "2026-12-10 staff 2: 1 wrong, 0 right, 1 invitations, 0 reset mails, 1 accounts",
            "2026-12-11 staff 2: 1 wrong, 0 right, 0 invitations, 0 reset mails, 1 accounts", "2 staff accounts"])

    def test_the_task_has_no_aws_role_and_runs_once(self):
        self.assertNotIn("task_role_arn", body("aws_ecs_task_definition.password_failures"))
        self.assertNotIn("triggers_replace", body("terraform_data.password_failures"))


if __name__ == "__main__":
    unittest.main()

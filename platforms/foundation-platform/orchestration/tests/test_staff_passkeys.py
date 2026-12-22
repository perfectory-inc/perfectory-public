"""Staff sign in with passkeys (contract identity.staff_passkeys): who is sent a link, whose password goes, and what the
task may do. The whole way was walked on a local Zitadel 4.21.0 with a real browser (2026-12-22)."""

import contextlib
import io
import json
import re
import unittest
import urllib.error

import aws_stack
from aws_stack import body

from foundation_dagster import collect_lane, staff_passkeys  # noqa: E402

GLASS = "break-glass"
READY = "AUTH_FACTOR_STATE_READY"


def text(address: str) -> str:
    return json.dumps(body(address), ensure_ascii=False)


class FakeZitadel:
    """The calls the step makes, over the people it holds: {id: (username, passkey ids, has a password)}."""

    def __init__(self, people, sign_ins=(), mails=True, refuse=None):
        self.people, self.sign_ins, self.mails, self.refuse = people, sign_ins, mails, refuse
        self.links, self.passwords = [], {}

    def __call__(self, request, timeout):
        path, sent = request.full_url.split("8080", 1)[1], json.loads(request.data or b"{}")
        if self.refuse and self.refuse in path:
            raise urllib.error.HTTPError(request.full_url, 403, "refused", {}, io.BytesIO(b""))
        return io.BytesIO(json.dumps(self.answer(path, sent)).encode())

    def answer(self, path, sent):
        if path == "/management/v1/orgs/me":
            return {"org": {"id": "77"}}
        if path == "/v2/users":
            assert {"organizationIdQuery": {"organizationId": "77"}} in sent["queries"], sent
            return {"result": [{"userId": person, "username": name} for person, (name, _, _) in self.people.items()]}
        if path == "/admin/v1/events/_search":
            if sent["eventTypes"] == [staff_passkeys.USED]:
                return {"events": [{"payload": {"webAuthNTokenId": key}} for key in self.sign_ins]}
            return {"events": [{}] * self.links.count(sent["aggregateId"]) if self.mails else []}
        person, call = re.fullmatch(r"/v2/users/(\d+)/(.+)", path).groups()
        name, keys, password = self.people[person]
        if call == "passkeys/_search":
            return {"result": [{"id": key, "state": READY} for key in keys] + [{"id": "half", "state": "AUTH_FACTOR_STATE_NOT_READY"}]}
        if call == "authentication_methods":
            return {"authMethodTypes": ["AUTHENTICATION_METHOD_TYPE_PASSWORD"] if password else []}
        if call == "passkeys/registration_link":
            self.links.append(person)
            self.template = sent["sendLink"]["urlTemplate"]
            return {}
        assert call == "password", path
        self.passwords[person] = sent["newPassword"]
        return {}


class TheStep(unittest.TestCase):
    def run_step(self, people, **more):
        zitadel, out = FakeZitadel({"1": (GLASS, [], True), **people}, **more), io.StringIO()
        with contextlib.redirect_stdout(out):
            staff_passkeys.run(staff_passkeys.Zitadel("http://localhost:8080", "id.example.test", "token", zitadel), GLASS,
                               sleep=lambda _: None)
        return zitadel, out.getvalue()

    def test_each_missing_passkey_is_one_link_to_the_new_login_page(self):
        zitadel, out = self.run_step({"2": ("a", [], True), "3": ("b", ["k1"], False)})
        self.assertEqual(sorted(zitadel.links), ["2", "2", "3"])
        self.assertTrue(zitadel.template.startswith("https://id.example.test/ui/v2/login/passkey/set?userId={{.UserID}}&"))
        self.assertLessEqual(len(zitadel.template.replace("id.example.test", "accounts.perfectory.io")), 200)
        self.assertEqual(zitadel.passwords, {})
        self.assertIn("2 people; 2 sent a link", out)

    def test_a_password_goes_only_after_each_passkey_signed_in_on_its_own(self):
        both = ["k1", "k2"]
        # A registration ends with a sign-in of its own, so one each is none yet.
        for sign_ins in ([], both, both + ["k1"], ["k1"] * 9):
            zitadel, out = self.run_step({"2": ("a", both, True)}, sign_ins=sign_ins)
            self.assertEqual((zitadel.passwords, zitadel.links), ({}, []), sign_ins)
            self.assertIn("1 still to sign in", out)
        first, out = self.run_step({"2": ("a", both, True)}, sign_ins=both * 2)
        second, _ = self.run_step({"2": ("a", both, True)}, sign_ins=both * 2)
        password = first.passwords["2"]["password"]
        self.assertNotEqual(password, second.passwords["2"]["password"])
        self.assertTrue(48 <= len(password) <= 72 and first.passwords["2"]["changeRequired"] is False)
        self.assertNotIn(password, out)

    def test_the_break_glass_account_and_one_without_a_password_are_left(self):
        zitadel, out = self.run_step({"2": ("a", ["k1", "k2"], False)}, sign_ins=["k1", "k2"] * 2)
        self.assertEqual((zitadel.passwords, zitadel.links), ({}, []))
        self.assertIn("1 already without", out)

    def test_it_fails_closed(self):
        with self.assertRaisesRegex(collect_lane.RunFailed, "not mailed"):
            self.run_step({"2": ("a", [], True)}, mails=False)
        with self.assertRaisesRegex(collect_lane.RunFailed, "HTTP 403"):
            self.run_step({"2": ("a", [], True)}, refuse="passkeys/_search")
        # A list without the break-glass account is not the staff's: nothing is asked of anyone on it.
        zitadel = FakeZitadel({"2": ("a", [], True)})
        with self.assertRaisesRegex(collect_lane.RunFailed, "nothing was changed"):
            staff_passkeys.run(staff_passkeys.Zitadel("http://localhost:8080", "id.example.test", "token", zitadel), GLASS)
        self.assertEqual(zitadel.links, [])


class TheCount(unittest.TestCase):
    def test_wrong_passwords_by_account_and_korean_day_without_a_name(self):
        people = [{"userId": "2", "username": "someone", "details": {"creationDate": "2026-12-02T00:00:00Z"}},
                  {"userId": "1", "username": GLASS, "details": {"creationDate": "2026-12-01T00:00:00Z"}}]
        wrong = [("2", "2026-12-10T14:59:59.1Z"), ("2", "2026-12-10T15:00:00Z"), ("8", "2026-12-10T01:00:00Z"), ("9", "2026-12-10T02:00:00Z")]

        def answer(request, timeout):
            path, sent = request.full_url.split("8080", 1)[1], json.loads(request.data or b"{}")
            events = [{"aggregate": {"id": who}, "creationDate": at} for who, at in wrong]
            reply = {"/management/v1/orgs/me": {"org": {"id": "77"}}, "/v2/users": {"result": people},
                     "/v2/organizations/_search": {"result": [{}, {}]},
                     "/admin/v1/events/_search": {"events": events if sent.get("eventTypes") == [staff_passkeys.WRONG_PASSWORD] else []}}[path]
            return io.BytesIO(json.dumps(reply).encode())

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            staff_passkeys.count_failures(staff_passkeys.Zitadel("http://localhost:8080", "id.example.test", "token", answer), GLASS)
        self.assertEqual([line.removeprefix("staff passkeys: ") for line in out.getvalue().splitlines()], [
            "2026-12-10 not staff: 2 wrong, 0 right, 2 accounts", "2026-12-10 staff 2: 1 wrong, 0 right, 1 accounts",
            "2026-12-11 staff 2: 1 wrong, 0 right, 1 accounts", "2 staff accounts, 2 organizations"])


class TheTask(unittest.TestCase):
    def test_the_switch_runs_it_once_a_value_and_counting_is_a_value_of_its_own(self):
        self.assertEqual(body("local.staff_passkeys_run"), "${local.identity_runs && local.contract.identity.staff_passkeys.run != null}")
        task, step = body("aws_ecs_task_definition.staff_passkeys"), body("terraform_data.staff_passkeys")
        self.assertIn("local.staff_passkeys_run", json.dumps(step["lifecycle"]))
        count = body("terraform_data.staff_password_failures")
        self.assertIn("staff_passkeys.count_failures", json.dumps(count["triggers_replace"]))
        self.assertIn("count-failures", json.dumps(count["provisioner"]))
        self.assertIn("local.contract.identity.staff_passkeys.run", json.dumps(step["triggers_replace"]))
        self.assertIn("terraform_data.identity_config", json.dumps(step["depends_on"]))
        self.assertIn("aws_security_group.identity_mail.id", json.dumps(step["provisioner"]))
        # No AWS call of its own: no task role.
        self.assertNotIn("task_role_arn", task)
        run = aws_stack.contract()["identity"]["staff_passkeys"]["run"]
        self.assertTrue(run is None or re.fullmatch(r"20\d\d-\d\d-\d\dT\d\d:\d\dZ", run), run)

    def test_with_the_switch_staff_have_no_password_reset_by_mail(self):
        zitadel = aws_stack.STACK.parent / "identity-zitadel"
        self.assertEqual(body("zitadel_login_policy.staff", zitadel)["hide_password_reset"], "${var.staff_passkeys}")
        self.assertIn("local.contract.identity.staff_passkeys.run != null", text("local.identity_config_inputs"))


if __name__ == "__main__":
    unittest.main()

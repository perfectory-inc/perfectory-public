"""Everyone of an organization signed out at once (foundation_dagster/sign_out.py, the word `sign_out`), here against a
fake Zitadel; and the words' tasks (infra/aws says.tf)."""

from __future__ import annotations

import contextlib
import io
import json
import pathlib
import re
import signal
import unittest
import urllib.error
from unittest import mock

import aws_stack
from foundation_dagster import service_back, sign_out, zitadel

STAFF, MEMBERS = sign_out.ORGANIZATIONS["staff"], sign_out.ORGANIZATIONS["members"]


class FakeZitadel:
    """Organizations that are on or off, and what the next switches answer before they are heard."""

    def __init__(self, mine: str = "1", answers: tuple = ()) -> None:
        self.ids, self.mine, self.answers = {STAFF: "2", MEMBERS: "3"}, mine, list(answers)
        self.off, self.switched = set(), []

    def __call__(self, request, timeout: int):
        path, body = request.full_url.removeprefix("http://localhost:8080"), json.loads(request.data or b"{}")
        if path == "/auth/v1/users/me":
            return self.say({"user": {"details": {"resourceOwner": self.mine}}})
        if path == "/v2/organizations/_search":
            [query] = body["queries"]
            named = self.ids.get(query["nameQuery"]["name"])
            return self.say({"result": [{"id": named}]} if named else {})
        organization, to = path.removeprefix("/v2/organizations/").split("/")
        self.switched.append(to)
        if self.answers and (answer := self.answers.pop(0)):
            raise answer
        if (organization in self.off) == (to == "deactivate"):
            raise refused(request.full_url, 400, f'{{"message": "already ({sign_out.ALREADY[to][6:]})", "id": "{sign_out.ALREADY[to]}"}}')
        (self.off.add if to == "deactivate" else self.off.discard)(organization)
        return self.say({})

    @staticmethod
    def say(body: dict) -> io.BytesIO:
        return io.BytesIO(json.dumps(body).encode())


def refused(url: str, code: int, said: str) -> urllib.error.HTTPError:
    return urllib.error.HTTPError(url, code, "no", {}, io.BytesIO(said.encode()))


class EveryoneIsSignedOut(unittest.TestCase):
    def sign(self, server: FakeZitadel, who: str) -> None:
        with contextlib.redirect_stdout(io.StringIO()):
            sign_out.sign_out(zitadel.caller("http://localhost:8080", "id.example", "t", server), who, sleep=lambda _seconds: None)

    def test_the_organization_is_off_for_a_moment_and_on_again(self) -> None:
        for who in ("staff", "members"):
            server = FakeZitadel()
            self.sign(server, who)
            self.assertEqual((server.switched, server.off), (["deactivate", "activate"], set()))

    def test_one_a_killed_task_left_off_is_turned_on(self) -> None:
        server = FakeZitadel()
        server.off.add("3")
        self.sign(server, "members")
        self.assertEqual(server.off, set())

    def test_a_call_that_is_not_heard_is_made_again(self) -> None:
        server = FakeZitadel(answers=(None, ConnectionResetError("gone"), refused("u", 503, "busy"), None))
        self.sign(server, "members")
        self.assertEqual((server.switched, server.off), (["deactivate", *["activate"] * 3], set()))

    def test_it_is_turned_on_even_when_turning_it_off_was_never_answered_or_broke_off(self) -> None:
        for answers in ([TimeoutError("slow")] * sign_out.TRIES, [SystemExit("broke off")]):
            server = FakeZitadel(answers=tuple(answers))
            server.off.add("3")
            with self.assertRaises(SystemExit):
                self.sign(server, "members")
            self.assertEqual((server.switched[-1], server.off), ("activate", set()))

    def test_one_that_stays_off_is_a_failure(self) -> None:
        with self.assertRaisesRegex(SystemExit, "activate failed: HTTP 503 busy"):
            self.sign(FakeZitadel(answers=(None, *(refused("u", 503, "busy") for _ in range(sign_out.TRIES)))), "members")

    def test_an_organization_it_cannot_name_or_signs_in_as_one_of_is_not_touched(self) -> None:
        for server in (FakeZitadel(mine="2"), FakeZitadel()):
            if server.mine == "1":
                server.ids.pop(STAFF)
            with self.assertRaises(SystemExit):
                self.sign(server, "staff")
            self.assertEqual(server.switched, [])

    def test_a_task_told_to_stop_goes_on_to_its_end(self) -> None:
        heard, environment = [], {"ZITADEL_URL": "http://localhost:8080", "ISSUER_HOST": "id.example", "ADMIN_TOKEN": "t"}
        with mock.patch.object(signal, "signal", side_effect=lambda *given: heard.append(given)), mock.patch.dict("os.environ", environment), \
                mock.patch.object(sign_out.sys, "argv", ["sign_out.py", "staff"]), \
                mock.patch.object(sign_out, "sign_out", side_effect=lambda _call, who: heard.append(who)):
            sign_out.main()
        self.assertEqual(heard, [(signal.SIGTERM, signal.SIG_IGN), "staff"])


class TheWords(unittest.TestCase):
    SCRIPTS = {"back": service_back, "sign_out": sign_out}

    KEYS = {"close", "open"}
    COUNTS = {"stop", "start"}

    def test_every_word_has_a_task_a_key_or_a_count(self) -> None:
        words = aws_stack.contract()["says"]["words"]
        stack = aws_stack.stack(aws_stack.STACK)
        tasks = stack["locals"]["say_tasks"]
        self.assertEqual(set(re.findall(r"^\s*(\w+) = (?:local\.identity_runs \? )?\{$", tasks, re.M)), set(self.SCRIPTS))
        for word, script in self.SCRIPTS.items():
            with self.subTest(word=word):
                task = stack["resource"]["aws_ecs_task_definition"][f"say_{word}"]["container_definitions"]
                self.assertIn(f'["python", "orchestration/foundation_dagster/{pathlib.Path(script.__file__).name}"]', task)
                [taken] = words[word]["takes"]
                self.assertIn(f"[$states.input.{taken}]", tasks)
        self.assertEqual(set(self.SCRIPTS) | self.KEYS | self.COUNTS, set(words))

    def test_the_words_that_close_and_open_write_what_they_take_and_their_own_key_alone(self) -> None:
        words = aws_stack.contract()["says"]["words"]
        keys = aws_stack.stack(aws_stack.STACK)["locals"]["say_keys"]
        written = {word: set(re.findall(r"\$states\.input\.(\w+)", str(key["key"]))) for word, key in keys.items()}
        self.assertEqual(written, {word: set(words[word]["takes"]) for word in self.KEYS})
        self.assertEqual(words["close"]["takes"]["what"], words["open"]["takes"]["what"], "what is closed can be opened")
        role = aws_stack.statements("data.aws_iam_policy_document.say_writes", aws_stack.STACK)["WriteTheFrontsStore"]
        self.assertEqual(role["actions"], ["cloudfront:DescribeKeyValueStore", "cloudfront-keyvaluestore:DescribeKeyValueStore",
                                           "cloudfront-keyvaluestore:${each.value.may}"])

    def test_stop_and_start_set_the_daemons_count_and_no_other_service(self) -> None:
        words, stack = aws_stack.contract()["says"]["words"], aws_stack.stack(aws_stack.STACK)
        self.assertEqual(stack["locals"]["say_counts"], {"stop": 0, "start": 1})
        self.assertEqual([words[word]["takes"] for word in sorted(self.COUNTS)], [{"what": "daemon"}] * 2)
        role = aws_stack.statements("data.aws_iam_policy_document.say_counts", aws_stack.STACK)["SetTheDaemonsCount"]
        self.assertEqual(role["actions"], ["ecs:UpdateService"])
        [service] = role["resources"]
        self.assertTrue(service.endswith('/${aws_ecs_service.dagster["daemon"].name}'), service)
        self.assertIn("desired_count", str(stack["resource"]["aws_ecs_service"]["dagster"]["lifecycle"]), "an apply would start it again")

    def test_who_may_be_signed_out_is_who_the_script_knows(self) -> None:
        self.assertEqual(aws_stack.contract()["says"]["words"]["sign_out"]["takes"]["who"].split("|"), list(sign_out.ORGANIZATIONS))

    def test_a_task_told_to_stop_has_the_time_for_every_try(self) -> None:
        task = aws_stack.stack(aws_stack.STACK)["resource"]["aws_ecs_task_definition"]["say_sign_out"]["container_definitions"]
        self.assertIn('dependsOn        = [{ containerName = "zitadel", condition = "HEALTHY" }]', task)
        self.assertGreater(int(re.search(r"stopTimeout\s*= (\d+)", task)[1]), 2 * sign_out.TRIES * (sign_out.TIMEOUT + sign_out.PAUSE) + 2 * sign_out.TIMEOUT)


if __name__ == "__main__":
    unittest.main()

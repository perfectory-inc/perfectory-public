"""One secret is one writer and one set of readers (contract secrets.rule, coordinator 2026-12-21): the contract declares
each secret's writers and readers, and this holds the stacks to it. A grant the declaration lacks fails here, as do two
secrets that share both, a value written into the state, and a reader of the state the contract does not name. What the
stacks grant is read from their files (secrets_terraform.py)."""

from __future__ import annotations

import datetime
import pathlib
import re
import unittest

import aws_stack
import secrets_terraform as stacks

SECRETS = aws_stack.contract()["secrets"]
DECLARED = SECRETS["declared"]
# Writers and readers no stack grants: people, and Cloudflare's own checks (contract secrets.declared_reason).
OUTSIDE = ("person:", "cloudflare:")
IN_STATE = re.compile(r"^# The state keeps .+ \(contract secrets\.in_state\)\.$")
# What a provider keeps in the state with no write-only field to move it to (contract secrets.in_state).
HELD = {"resource": ("cloudflare_account_token", "cloudflare_zero_trust_access_service_token", "random_password",
                     "cloudflare_zero_trust_access_identity_provider", "cloudflare_notification_policy_webhooks"),
        "data": ("cloudflare_zero_trust_tunnel_cloudflared_token",)}


def inside(tokens) -> set[str]:
    return {token for token in tokens if not token.startswith(OUTSIDE)}


class EverySecretIsDeclared(unittest.TestCase):
    def test_the_declaration_names_every_secret_the_stacks_make_and_no_other(self) -> None:
        self.assertEqual(sorted(DECLARED), sorted(stacks.made()))

    def test_its_readers_are_the_grants_the_stacks_make(self) -> None:
        for secret, readers in stacks.readers().items():
            with self.subTest(secret):
                granted = {reader for reader in readers if not reader.startswith(stacks.DERIVED)}
                self.assertEqual(sorted(granted), sorted(inside(DECLARED[secret]["readers"])))

    def test_its_writers_are_the_stacks_and_roles_that_write_it(self) -> None:
        for secret, writers in stacks.writers().items():
            with self.subTest(secret):
                self.assertEqual(sorted(writers), sorted(inside(DECLARED[secret]["writers"])))

    def test_every_secret_has_a_writer_and_a_reader(self) -> None:
        for secret, declared in DECLARED.items():
            with self.subTest(secret):
                self.assertTrue(declared["writers"])
                self.assertTrue(set(declared["readers"]) | stacks.derived()[secret])


# What says neither yet: two slots hold no value, and two sources show their key's last day to its owner alone.
SAYS_NEITHER = {"perfectory-platform/identity-member-idps", "perfectory-platform/member-api-identity-agency",
                "perfectory-platform/source/data-go-kr-service-key", "perfectory-platform/source/juso-app-key"}


class AnOutsideKeySaysWhenItEnds(unittest.TestCase):
    """An outside key stops working on a day no one here chose. Its declaration says that day, which the morning letter
    reads, or what tells us once it is refused (contract secrets.declared_reason)."""

    def test_a_value_a_person_puts_in_says_its_last_day_or_what_tells(self) -> None:
        neither = {secret for secret, declared in DECLARED.items() if "ends" not in declared and "never_ends" not in declared
                   and any(writer.startswith("person:") for writer in declared["writers"])}
        self.assertEqual(neither, SAYS_NEITHER)

    def test_it_says_one_and_a_day_is_a_day(self) -> None:
        for secret, declared in DECLARED.items():
            with self.subTest(secret):
                self.assertFalse({"ends", "never_ends"} <= set(declared))
                if "ends" in declared:
                    self.assertEqual(datetime.date.fromisoformat(declared["ends"]).isoformat(), declared["ends"])

    def test_what_tells_is_there(self) -> None:
        platform = stacks.INFRA.parent
        alarms = {f"aws_cloudwatch_metric_alarm.{name}" for path in stacks.INFRA.glob("*/*.tf")
                  for name in re.findall(r'^resource "aws_cloudwatch_metric_alarm" "(\w+)"', path.read_text(encoding="utf-8"), re.M)}
        sensors = set(re.findall(r'^@sensor\(name="(\w+)"', (platform / "orchestration" / "foundation_dagster" / "alerts.py")
                                 .read_text(encoding="utf-8"), re.M))
        workflows = {path.name for path in (platform.parents[1] / ".github" / "workflows").glob("*.yml")}
        by_hand = {f"infra/{path.name}" for path in stacks.INFRA.iterdir() if path.is_dir()}
        for secret, declared in DECLARED.items():
            if "never_ends" in declared:
                with self.subTest(secret):
                    self.assertIn(declared["never_ends"], alarms | sensors | workflows | by_hand)


# It gets the loads as readers in the deploy after the one that makes it: a plan of infra/aws looks a secret up, and a
# branch is planned before infra/aws-base is applied.
READ_NEXT = {"perfectory-platform/foundation-reader"}


class NoTwoSecretsShareTheirWriterAndReaders(unittest.TestCase):
    def test_each_writer_and_reader_set_is_one_secret(self) -> None:
        seen: dict[tuple, str] = {}
        for secret, declared in DECLARED.items():
            if secret in READ_NEXT:
                continue
            key = (frozenset(declared["writers"]), frozenset(declared["readers"]) | stacks.derived()[secret])
            with self.subTest(secret):
                self.assertNotIn(key, seen, f"{secret} shares its writers and readers with {seen.get(key)}: one secret")
            seen[key] = secret


class NoSecretValueInTheState(unittest.TestCase):
    def test_every_version_is_written_write_only(self) -> None:
        for name in stacks.STACKS:
            for block, version in stacks.stack(name)["resource"].get("aws_secretsmanager_secret_version", {}).items():
                with self.subTest(f"{name}:{block}"):
                    self.assertNotIn("secret_string", version)
                    self.assertNotIn("secret_binary", version)
                    self.assertIn("secret_string_wo", version)

    def test_a_value_read_into_the_state_is_declared_with_why(self) -> None:
        for secret in stacks.data_reads():
            with self.subTest(secret):
                self.assertTrue(DECLARED[secret].get("in_state"))
        self.assertEqual(sorted(stacks.data_reads()), sorted(s for s, d in DECLARED.items() if "in_state" in d))

    def test_every_value_a_provider_keeps_in_the_state_is_marked_where_it_is_made(self) -> None:
        for directory in ("identity-edge", "cloudflare-tokens"):
            for path in sorted((stacks.INFRA / directory).glob("*.tf")):
                lines = path.read_text(encoding="utf-8").splitlines()
                for index, line in enumerate(lines):
                    found = re.match(r'^(resource|data) "([a-z_]+)" "([a-z_]+)" \{$', line)
                    if found and found.group(2) in HELD[found.group(1)] and found.group(3) != "imported":
                        with self.subTest(f"{path.name}:{found.group(3)}"):
                            self.assertRegex(lines[index - 1], IN_STATE)


class TheStateIsReadByTheDeclaredRolesAlone(unittest.TestCase):
    def test_the_state_bucket_and_keys_are_read_by_the_contract_s_list(self) -> None:
        self.assertEqual({key: sorted(value) for key, value in stacks.state_readers().items()}, SECRETS["state_readers"])


class TheReaderOfTheStacksFilesSeesWhatItShould(unittest.TestCase):
    """The resolver itself, on what it must find: a lane's grants come from the contract, and nothing stays unread."""

    def test_a_lane_reads_its_database_role_and_its_source_keys(self) -> None:
        lanes = aws_stack.contract()["collect"]["lanes"]
        lane, value = next((id, lane) for id, lane in sorted(lanes.items()) if lane.get("secrets"))
        for slot in value["secrets"]:
            self.assertIn(f"aws:lane[{lane}]", stacks.readers()[stacks._addresses("aws")[f"aws_secretsmanager_secret.source[{slot}]"]])

    def test_every_secret_arn_a_document_names_is_resolved(self) -> None:
        stacks.readers(), stacks.writers()
        self.assertEqual(stacks.UNREAD, set())

    def test_the_state_s_bucket_is_its_contract_name(self) -> None:
        self.assertTrue(pathlib.Path(stacks.INFRA / "aws-ci-root").is_dir())
        self.assertIn("aws-ci-root:plan", stacks.state_readers()["bucket"])


if __name__ == "__main__":
    unittest.main()

"""The retention list is the one place a kind of personal data gets its period (config/privacy-retention.contract.json).

A member or listing table nobody classified is personal data with no period and no erasure; a backup period the policy
sentence does not match promises a member less than the backups keep. These tests refuse both.
"""

import json
import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
CONTRACT = PLATFORM / "config/privacy-retention.contract.json"
PLATFORM_CONTRACT = PLATFORM / "config/aws-platform.contract.json"
MIGRATIONS = sorted((PLATFORM / "migrations").glob("*.sql"))


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def at(document, dotted):
    for part in dotted.split("."):
        document = document[part]
    return document


def created_tables():
    pattern = re.compile(r"CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?((?:member|listing)\.[a-z_]+)", re.IGNORECASE)
    return {match.lower() for path in MIGRATIONS for match in pattern.findall(path.read_text(encoding="utf-8"))}


class RetentionContract(unittest.TestCase):
    def setUp(self):
        self.contract = load(CONTRACT)
        self.platform = load(PLATFORM_CONTRACT)

    def test_every_member_and_listing_table_is_classified(self):
        stores = [store for kind in self.contract["kinds"] for store in kind["stores"]]
        self.assertEqual(len(stores), len(set(stores)), "a store belongs to one kind")
        classified = set(stores) | set(self.contract["not_personal"])
        tables = created_tables()
        self.assertIn("member.contact_version", tables)
        self.assertEqual(tables - classified, set(), "a member or listing table with no retention kind")

    def test_each_kind_says_what_leaving_does(self):
        for kind in self.contract["kinds"]:
            with self.subTest(kind=kind["kind"]):
                self.assertIn(kind["on_leave"], {"erase", "keep", "id_only"})
                self.assertTrue(kind["basis"].strip())
                if kind["on_leave"] == "erase":
                    self.assertEqual(kind["days"], 0)
                elif kind["on_leave"] == "keep":
                    self.assertIsInstance(kind["days"], int)
                    self.assertGreater(kind["days"], 0)
                else:
                    self.assertIsNone(kind["days"])

    def test_the_backup_sentence_matches_the_backups_the_stack_keeps(self):
        backup = self.contract["backup"]
        pitr = at(self.platform, backup["pitr_days_from"])
        monthly = at(self.platform, backup["monthly_days_from"])

        def spoken(days):
            return f"{days // 365}년" if days % 365 == 0 else f"{days}일"

        self.assertIn(f"매일 백업은 최대 {spoken(pitr)}", backup["notice"])
        self.assertIn(f"매월 1일 백업은 최대 {spoken(monthly)}", backup["notice"])

    def test_an_unreviewed_period_says_so_where_a_member_reads_it(self):
        if self.contract["legal_review"] != "done":
            self.assertIn("법무 확인 전", self.contract["backup"]["notice"])


if __name__ == "__main__":
    unittest.main()

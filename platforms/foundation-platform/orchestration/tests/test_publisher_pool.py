"""What collect.commands says of every lane's command is what its code does: it reads the names under its prefix, and its
pool is the one config/ledger-database.contract.json sizes, so the run queue can count each lane's connections.

A command that says it opens no database is given no address of it (test_aws_collect_lane.py), so one that opens it after
all fails at once; here one that says it does must reach the code that opens it.
"""

from __future__ import annotations

import json
import pathlib
import re
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration"))
from foundation_dagster import code_versions, collect_lane  # noqa: E402

CONTRACT = PLATFORM / "config" / "ledger-database.contract.json"
POOL = "crates/publisher/foundation-publisher-core/src/ledger_pool.rs"
OPENS = re.compile(r"\bledger_pool::connect\(")
OWN_POOL = re.compile(r"\bPgPool::connect\(|\bPgPoolOptions\b|\bPgConnection::connect\b")


def reached():
    """{command: the code of every module it reaches}, by file."""
    return {command: {path: code_versions._code(PLATFORM, path)
                      for path in code_versions.reach(PLATFORM, code_versions.arm_modules(PLATFORM, command))}
            for command in collect_lane.contract()["collect"]["commands"]}


class EveryCommandIsWhatTheContractSays(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.commands, cls.code = collect_lane.contract()["collect"]["commands"], reached()

    def test_a_command_reads_the_names_under_its_prefix(self) -> None:
        unread = [command for command, said in self.commands.items()
                  if not any(said["env_prefix"] in text for text in self.code[command].values())]
        self.assertEqual(unread, [])

    def test_a_command_that_says_it_opens_the_database_reaches_the_code_that_does(self) -> None:
        never = [command for command, said in self.commands.items() if said["opens_database"]
                 and not any(OPENS.search(text) for text in self.code[command].values())]
        self.assertEqual(never, [])

    def test_no_command_makes_a_pool_of_its_own(self) -> None:
        # In the crates the commands are of: one they use may be another program's too, with its own pool.
        own = {path for command, files in self.code.items() for path, text in files.items() if OWN_POOL.search(text)
               and any(path.startswith(f"{crate}/") for crate, _ in code_versions.arm_modules(PLATFORM, command))}
        self.assertEqual(own, set())

    def test_the_contract_sizes_a_run_s_pool(self) -> None:
        self.assertGreaterEqual(json.loads(CONTRACT.read_text(encoding="utf-8"))["publisher_pool"]["connections"], 1)
        core = (PLATFORM / POOL).read_text(encoding="utf-8")
        self.assertIn('include_str!("../../../../config/ledger-database.contract.json")', core)
        self.assertIn(".max_connections(publisher_pool()?.connections)", core)


if __name__ == "__main__":
    unittest.main()

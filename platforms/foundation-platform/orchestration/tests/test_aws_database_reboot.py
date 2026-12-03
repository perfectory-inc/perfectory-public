"""The platform database restarts in the apply when a static parameter of its group changes (root ADR-0630 §5,
2026-12-04 note): #1872's class change restarted perfectory-platform before RDS applied the new parameter group, which
stayed pending-reboot, so max_connections 150 was not in effect.

The stack is read as its parser reads it (aws_stack.py); reboot-database.sh runs against a fake `aws` that answers as
RDS does and records the calls.
"""

from __future__ import annotations

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

import aws_stack
from aws_stack import body, references

SCRIPT = aws_stack.STACK / "reboot-database.sh"
# A fake `aws`: records each call and answers describe-db-instances with the next status of STATUSES.
FAKE_AWS = """#!/usr/bin/env bash
echo "$*" >> "$CALLS"
if [ "$2" = describe-db-instances ]; then
  head -n 1 "$STATUSES"
  tail -n +2 "$STATUSES" > "$STATUSES.next"; mv "$STATUSES.next" "$STATUSES"
fi
"""


class TheDatabaseRestartsWhenAStaticParameterChanges(unittest.TestCase):
    def test_a_change_of_the_group_s_values_runs_the_reboot_after_the_instance(self) -> None:
        reboot = body("terraform_data.database_reboot")
        self.assertEqual(references(reboot["triggers_replace"]), ["aws_db_parameter_group.platform.parameter"])
        [run] = reboot["provisioner"]["local-exec"]
        self.assertEqual(run["command"], "${path.module}/reboot-database.sh")
        # The instance's identifier, so the reboot comes after the instance took the group.
        self.assertEqual(references(run["environment"]["DB_INSTANCE"]), ["aws_db_instance.platform.identifier"])
        self.assertEqual(body("aws_db_instance.platform")["parameter_group_name"],
                         "${aws_db_parameter_group.platform.name}")

    def run_script(self, statuses: list[str]) -> list[str]:
        bash = shutil.which("bash")
        if bash is None:
            self.skipTest("no bash here")
        with tempfile.TemporaryDirectory() as directory:
            work = pathlib.Path(directory)
            fake = work / "aws"
            fake.write_text(FAKE_AWS, encoding="utf-8", newline="\n")
            fake.chmod(0o755)
            (work / "statuses").write_text("".join(f"{status}\n" for status in statuses), encoding="utf-8",
                                            newline="\n")
            env = {**os.environ, "PATH": f"{work}{os.pathsep}{os.environ['PATH']}", "CALLS": str(work / "calls"),
                   "STATUSES": str(work / "statuses"), "REGION": "ap-northeast-2", "DB_INSTANCE": "synthetic-db"}
            subprocess.run([bash, str(SCRIPT)], env=env, check=True, capture_output=True, text=True)
            return [line.split()[1] for line in (work / "calls").read_text(encoding="utf-8").splitlines()]

    def test_it_reboots_only_when_rds_says_the_group_waits_for_one(self) -> None:
        self.assertEqual(self.run_script(["pending-reboot", "in-sync"]),
                         ["wait", "describe-db-instances", "reboot-db-instance", "wait", "describe-db-instances"])
        self.assertEqual(self.run_script(["in-sync"]), ["wait", "describe-db-instances"], "nothing owed, no restart")

    def test_it_waits_while_rds_is_taking_the_group_in(self) -> None:
        self.assertEqual(self.run_script(["applying", "pending-reboot", "in-sync"]),
                         ["wait", "describe-db-instances", "describe-db-instances", "reboot-db-instance", "wait",
                          "describe-db-instances"])


if __name__ == "__main__":
    unittest.main()

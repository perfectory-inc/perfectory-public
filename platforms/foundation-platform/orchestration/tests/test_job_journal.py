"""A failure inside a job script's function reaches its ERR trap (root ADR-0174).

The journal helper (scripts/ops/job-journal.sh) left with the last jobs that kept a journal, the intelligence document
jobs (2026-12-18, SSOT item 24); what stays is the rule every script with an ERR trap keeps.
"""

import pathlib
import re
import subprocess
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
OPS = PLATFORM / "scripts/ops"

ERR_TRAP = re.compile(r"^\s*trap .*\bERR\b", re.M)


class AFailureInAFunctionReachesTheTrap(unittest.TestCase):
    """2026-10-15: lineage-stewardship-cycle.sh failed inside its `spark` function and the unit's
    journal showed only "exit 1". Bash runs an ERR trap inside a function only under errtrace
    (`set -E`); without it `set -e` exits from the function and the trap that would have printed
    the failed line and the run log's end never runs."""

    SCRIPT = "trap 'echo \"trapped at $LINENO\" >&2' ERR; step() { false; }; step; echo unreachable"

    def test_without_errtrace_the_trap_is_skipped_and_with_it_the_trap_runs(self):
        for flags, trapped in (("-euo pipefail", False), ("-Eeuo pipefail", True)):
            with self.subTest(flags=flags):
                result = subprocess.run(["bash", "-c", f"set {flags}; {self.SCRIPT}"],
                                        capture_output=True, text=True, timeout=60, check=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertNotIn("unreachable", result.stdout)
                self.assertEqual("trapped at" in result.stderr, trapped, result.stderr)

    def test_every_script_with_an_err_trap_sets_errtrace(self):
        missing = [path.name for path in sorted(OPS.glob("*.sh"))
                   if ERR_TRAP.search(text := path.read_text(encoding="utf-8"))
                   and not re.search(r"^set -[a-zA-Z]*E[a-zA-Z]*", text, re.M)]
        self.assertEqual(missing, [], "these scripts' ERR trap never runs for a failure inside a function; "
                                      "use set -Eeuo pipefail")


if __name__ == "__main__":
    unittest.main()

"""A failed unit's notice reaches Slack and names the unit, its owner and its runbook.

scripts/ops/notify-unit-failure.sh is what `foundation-unit-failed@` runs for the intelligence units'
`OnFailure=`; Slack answers HTTP 200 with `"ok": false` on a refused post, and that fails the script.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

AREA = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = AREA / "scripts" / "ops" / "notify-unit-failure.sh"
UNIT = "foundation-intelligence-document-text.service"

SYSTEMCTL = """#!/usr/bin/env bash
# systemctl show -p <Property> --value <unit>: the value from STUB_<Property>.
var="STUB_$3"
printf '%s\\n' "${!var:-}"
"""
CURL = """#!/usr/bin/env python3
import json, os, sys
with open(os.environ["CALLS"], "a", encoding="utf-8") as calls:
    calls.write(json.dumps(sys.argv[1:]) + "\\n")
print('{"ok": true}')
"""


@unittest.skipUnless(sys.platform != "win32" and shutil.which("bash") and shutil.which("python3"),
                     "the host's bash and python3 run the script (the Linux CI runner)")
class NotifyUnitFailure(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)
        bin_dir = self.dir / "bin"
        bin_dir.mkdir()
        for name, body in (("systemctl", SYSTEMCTL), ("curl", CURL), ("hostname", "#!/usr/bin/env bash\necho host\n")):
            (bin_dir / name).write_text(body, encoding="utf-8", newline="\n")
            (bin_dir / name).chmod(0o755)
        token = self.dir / "token"
        token.write_text("synthetic-token\n", encoding="utf-8")
        self.calls = self.dir / "calls"
        self.env = {
            **os.environ,
            "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
            "CALLS": str(self.calls),
            "FOUNDATION_SOURCE_SWEEP_SLACK_TOKEN_FILE": str(token),
            "STUB_Result": "exit-code",
            "STUB_Documentation": "file:///runbook.md",
        }

    def run_script(self, *args, **stubs):
        result = subprocess.run(["bash", str(SCRIPT), *args], env={**self.env, **stubs},
                                capture_output=True, text=True, encoding="utf-8", check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        return [json.loads(line) for line in self.calls.read_text(encoding="utf-8").splitlines()]

    def test_a_failure_is_one_slack_post_naming_the_unit_and_its_runbook(self):
        [call] = self.run_script(UNIT)
        self.assertEqual(call[-1], "https://slack.com/api/chat.postMessage")
        text = json.loads(call[call.index("-d") + 1])["text"]
        self.assertIn(UNIT, text)
        self.assertIn("런북: file:///runbook.md", text)

    def test_the_notice_names_the_units_owner(self):
        # Root ADR-0445: 2026-11-01..07 nine failures were posted with nobody named, and sat for days.
        fragment = self.dir / UNIT
        fragment.write_text("[Unit]\nX-Foundation-Owner=platform\n", encoding="utf-8")
        [call] = self.run_script(UNIT, STUB_FragmentPath=str(fragment))
        self.assertIn("주인: platform", json.loads(call[call.index("-d") + 1])["text"])


if __name__ == "__main__":
    unittest.main()

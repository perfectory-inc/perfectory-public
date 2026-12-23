#!/usr/bin/env python3
"""Every secret shape .gitleaks.toml adds to the tool's own is caught by the tool, and an ordinary UUID is not."""

import hashlib
import json
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
UUID = "7c1f0b52-93ad-4e68-b1d7-5a90c3e4f826"
TOKEN = hashlib.sha256(b"planted").hexdigest()
# Put together here, so the scan of this repository does not find them in this file.
BAD = {
    "vworld-api-key": ["VWORLD_API" + "_KEY=" + UUID, '{"vworld-api' + '-key": "' + UUID.upper() + '"}',
                       "https://api." + "vworld.kr/req/data?" + "key=" + UUID],
    "naver-maps-credential-assignment": ["NAVER_MAPS_CLIENT" + "_SECRET=" + TOKEN[:30]],
    "naver-maps-credential-property": ["naverMapsClient" + "Id: '" + TOKEN[:12] + "'"],
    "zitadel-key": ["ZITADEL_API" + "_KEY=" + TOKEN],
    "korean-data-go-kr-key": ["service" + "Key=" + TOKEN + "%2B%3D%3D"],
    "private-key-body-without-header": ["MIIEvg" + "IBADANBgkqhkiG9w0BAQEFAASC" + TOKEN],
}
GOOD = ['let vworld_run_id = "' + UUID + '";', "source=vworld/run_id=" + UUID]


class GitleaksRules(unittest.TestCase):
    def test_each_rule_finds_its_example_and_the_ordinary_lines_pass(self) -> None:
        lines = [(rule, line) for rule, examples in BAD.items() for line in examples] + [(None, line) for line in GOOD]
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "planted.txt").write_text("\n".join(line for _, line in lines), encoding="utf-8")
            done = subprocess.run(
                [sys.executable, str(ROOT / "scripts/ci/aqua.py"), "exec", "--", "gitleaks", "dir", folder, "--no-banner",
                 "--config", str(ROOT / ".gitleaks.toml"), "--report-format", "json", "--report-path", "-"],
                cwd=ROOT, capture_output=True, text=True, encoding="utf-8", check=False)
        self.assertEqual(done.returncode, 1, done.stderr)
        found = {(finding["StartLine"], finding["RuleID"]) for finding in json.loads(done.stdout)}
        for number, (rule, line) in enumerate(lines, 1):
            with self.subTest(rule=rule, line=number):
                here = {name for at, name in found if at == number}
                self.assertTrue(rule in here if rule else not here, (here, line))

    def test_every_rule_this_repository_adds_has_an_example(self) -> None:
        rules = tomllib.loads((ROOT / ".gitleaks.toml").read_text(encoding="utf-8"))["rules"]
        self.assertEqual({rule["id"] for rule in rules}, set(BAD))


if __name__ == "__main__":
    unittest.main()

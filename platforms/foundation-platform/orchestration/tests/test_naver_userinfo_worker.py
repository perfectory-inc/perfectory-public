"""Naver's flat user endpoint (contract identity.member_login.naver_userinfo; infra/identity-edge naver-userinfo.tf).

Zitadel's generic OAuth provider reads the user id as one top-level key; this Worker answers Naver's profile flat. These
tests run the Worker's own tests and keep the Zitadel's Naver provider pointed at the Worker's hostname.
"""

from __future__ import annotations

import json
import pathlib
import shutil
import subprocess
import unittest

from aws_stack import body

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
EDGE = PLATFORM / "infra" / "identity-edge"
AWS = PLATFORM / "infra" / "aws"
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))


class TheNaverUserinfoWorker(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_the_workers_own_tests_pass(self) -> None:
        run = subprocess.run(["node", "--test", str(EDGE / "naver-userinfo.test.mjs")], capture_output=True,
                             encoding="utf-8", check=False)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_the_worker_answers_on_the_contracts_hostname_and_the_zitadel_calls_it_there(self) -> None:
        worker = CONTRACT["identity"]["member_login"]["naver_userinfo"]
        domain = body("cloudflare_workers_custom_domain.naver_userinfo", EDGE)
        self.assertEqual(domain["hostname"], "${local.naver_userinfo.hostname}")
        self.assertTrue(worker["hostname"].endswith(".perfectory.io"))
        inputs = body("local.identity_config_inputs", AWS)
        self.assertIn({"name": "TF_VAR_naver_userinfo_url",
                       "value": "https://${local.contract.identity.member_login.naver_userinfo.hostname}/v1/nid/me"},
                      inputs)


if __name__ == "__main__":
    unittest.main()

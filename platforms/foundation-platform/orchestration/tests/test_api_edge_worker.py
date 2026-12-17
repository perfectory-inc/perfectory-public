"""The API platform's edge Worker (root ADR-0655 decision 6; contract api_edge; infra/identity-edge api-edge.tf).

The Worker serves the routes the fronted services' OpenAPI documents declare and reaches each service's hostname with
one Access service token. These tests run the Worker's own tests and keep every fronted service admitting that token.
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
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))


class TheApiEdge(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_the_workers_own_tests_pass(self) -> None:
        run = subprocess.run(["node", "--test", str(EDGE / "api-edge.test.mjs")], capture_output=True, encoding="utf-8",
                             check=False)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_every_fronted_service_has_a_hostname_a_document_and_admits_the_edge(self) -> None:
        apis = CONTRACT["api_edge"]["apis"]
        self.assertTrue(apis)
        for service, document in apis.items():
            self.assertTrue(CONTRACT[service]["hostname"], service)
            paths = json.loads((PLATFORM / document).read_text(encoding="utf-8"))["paths"]
            self.assertTrue(paths, document)
            policies = body(f"cloudflare_zero_trust_access_application.{service}", EDGE)["policies"]
            self.assertIn("${cloudflare_zero_trust_access_policy.api_edge.id}", [p["id"] for p in policies], service)


if __name__ == "__main__":
    unittest.main()

"""The console's sign-in relay is trusted by the AWS Zitadel (W130c, 2026-12-11).

Dawneer relays Zitadel's browser paths and names its own origin in x-zitadel-public-host (root ADR-0434 §2); Zitadel
honours that only for a trusted domain of the instance. The AWS port had dropped the host era's trusted-domain step,
so every relayed sign-in answered QUERY-IuGh1 "public domain not trusted" and the owner was locked out.
"""

from __future__ import annotations

import json
import unittest
from urllib.parse import urlsplit

import aws_stack

REPO = aws_stack.PLATFORM.parents[1]
APPLICATIONS = REPO / "platforms" / "identity-platform" / "config" / "staff-console-applications.v1.json"
ZITADEL = aws_stack.PLATFORM / "infra" / "identity-zitadel" / "main.tf"


def console_hosts() -> set[str]:
    apps = json.loads(APPLICATIONS.read_text(encoding="utf-8"))["applications"]
    return {
        urlsplit(uri).hostname
        for app in apps
        if not app["dev_mode"]
        for uri in app["redirect_uris"]
        if urlsplit(uri).scheme == "https"
    }


class TheConsoleRelayIsTrusted(unittest.TestCase):
    def test_the_consoles_public_origin_is_one_of_the_trusted_hosts(self) -> None:
        # The relay names DAWNEER_PUBLIC_BASE_URL (infra/aws staff.tf, from the contract's staff.public_base_url);
        # the trusted set is the console apps' https redirect hosts. The two must meet, or sign-in breaks.
        contract = json.loads((aws_stack.PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        public = urlsplit(contract["staff"]["public_base_url"])
        self.assertEqual(public.scheme, "https")
        self.assertIn(public.hostname, console_hosts())

    def test_every_console_host_is_trusted_and_proven_through_the_relays_headers(self) -> None:
        main = ZITADEL.read_text(encoding="utf-8")
        self.assertIn('resource "zitadel_instance_trusted_domain" "console"', main)
        self.assertIn("for_each = local.console_public_hosts", main)
        self.assertIn('if startswith(uri, "https://")', main)
        proof = main.split('resource "terraform_data" "console_relay_proof"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn("for_each         = zitadel_instance_trusted_domain.console", proof)
        self.assertIn("plantimestamp()", proof)
        for header in ("x-zitadel-instance-host: $INSTANCE", "x-zitadel-public-host: $PUBLIC", "x-forwarded-proto: https"):
            self.assertIn(header, proof)
        self.assertNotIn("; else", proof)


if __name__ == "__main__":
    unittest.main()

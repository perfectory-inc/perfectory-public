"""The identity tunnel opens only the public paths (W130 security review, contract identity.public_paths).

Zitadel serves its login and OIDC beside its management, admin and system APIs and its console on one port. The
tunnel's one route to it names the public path prefixes as a regular expression and every other request answers 404 at
the edge; staff administer Zitadel through SSM port forwarding. These tests keep the route restricted and keep the
administrative prefixes out of the list.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

from aws_stack import body

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
EDGE = PLATFORM / "infra" / "identity-edge"
CONTRACT = PLATFORM / "config" / "aws-platform.contract.json"
# Zitadel's administrative surfaces (its API prefixes and its console): never reachable through the tunnel.
ADMINISTRATIVE = ["/management/", "/admin/", "/system/", "/auth/v1/", "/ui/console", "/zitadel.", "/debug/", "/v2/"]


class TheTunnelOpensOnlyThePublicPaths(unittest.TestCase):
    def setUp(self) -> None:
        self.identity = json.loads(CONTRACT.read_text(encoding="utf-8"))["identity"]

    def test_the_route_to_zitadel_names_the_public_paths_and_the_rest_is_404(self) -> None:
        config = body("cloudflare_zero_trust_tunnel_cloudflared_config.identity", EDGE)["config"]
        ingress = config["ingress"]
        self.assertEqual(ingress[-1], {"service": "http_status:404"})
        for rule in ingress[:-1]:
            self.assertEqual(rule.get("path"), "${local.public_path}", rule)
        self.assertIn("local.identity.public_paths", (EDGE / "main.tf").read_text(encoding="utf-8"))

    def test_no_administrative_prefix_is_public(self) -> None:
        paths = self.identity["public_paths"]
        self.assertTrue(paths)
        for path in paths:
            self.assertTrue(path.startswith("/"), path)
            for administrative in ADMINISTRATIVE:
                self.assertFalse(path.startswith(administrative) or administrative.startswith(path), (path, administrative))

    def test_the_rate_limited_paths_are_public_ones(self) -> None:
        for path in self.identity["rate_limit"]["paths"]:
            self.assertTrue(any(path.startswith(public) for public in self.identity["public_paths"]), path)

    def test_the_regular_expression_admits_exactly_the_prefixes(self) -> None:
        # The expression the stack renders, built the same way (dots escaped, anchored at the start).
        expression = re.compile("^(" + "|".join(path.replace(".", "\.") for path in self.identity["public_paths"]) + ")")
        for path in ("/oauth/v2/token", "/.well-known/openid-configuration", "/ui/login/login", "/oidc/v1/userinfo"):
            self.assertTrue(expression.match(path), path)
        for path in ("/management/v1/orgs/me", "/admin/v1/instances", "/ui/console/", "/xwell-known/x", "/zitadel.user.v2.UserService/X"):
            self.assertFalse(expression.match(path), path)


if __name__ == "__main__":
    unittest.main()

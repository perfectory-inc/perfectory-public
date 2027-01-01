"""The identity edge beyond what a plan shows (infra/identity-edge/tests says what each name leads to and who may pass): the
Workers' own code, what is never destroyed, a token written write-only, every Access application's tunnel, one added later
too, and the load test's switch."""

from __future__ import annotations

import json
import pathlib
import shutil
import subprocess
import time
import unittest

import aws_stack
from aws_stack import body

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
EDGE = PLATFORM / "infra" / "identity-edge"
CONTRACT = PLATFORM / "config" / "aws-platform.contract.json"


class AMailedLinkOpensTheNewPage(unittest.TestCase):
    def setUp(self) -> None:
        self.identity = json.loads(CONTRACT.read_text(encoding="utf-8"))["identity"]

    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_a_link_zitadel_mails_to_an_old_page_opens_the_new_one(self) -> None:
        self.assertIn(f'const NEW = "{self.identity["service"]["login_path"]}";', (EDGE / "login-links.mjs").read_text(encoding="utf-8"))
        run = subprocess.run(["node", "--test", str(EDGE / "login-links.test.mjs")], capture_output=True, encoding="utf-8", check=False)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


class EveryOperationSaysWhoMayAsk(unittest.TestCase):
    def test_each_operation_the_api_edge_answers_says_who_may_ask_it(self) -> None:
        # The edge takes its routes from these documents, so an operation that names no security would answer anyone
        # unseen: `[{}]` says anyone may (OpenAPI 3.1, security requirement object).
        for service, document in json.loads(CONTRACT.read_text(encoding="utf-8"))["api_edge"]["apis"].items():
            described = json.loads((PLATFORM / document).read_text(encoding="utf-8"))
            for path, operations in described["paths"].items():
                for method, operation in operations.items():
                    if method in ("get", "put", "post", "delete", "patch"):
                        self.assertTrue(operation.get("security", described.get("security")), (service, method, path))


class TheConsoleEdgeIsAdoptedByImport(unittest.TestCase):
    """W130c: the console's edge leaves the host's apply for this stack by import,
    so nothing is destroyed or re-created."""

    def test_the_console_edge_is_this_stack_s_and_the_pin_left_its_state(self) -> None:
        here = aws_stack.stack(EDGE)["resource"]
        # Every object the host's former edge stack made (W142b deleted it) is a resource here.
        self.assertLessEqual({"cloudflare_zero_trust_organization", "cloudflare_zero_trust_access_policy",
                              "cloudflare_zero_trust_access_application", "cloudflare_zero_trust_tunnel_cloudflared",
                              "cloudflare_zero_trust_tunnel_cloudflared_config", "cloudflare_dns_record"}, set(here))
        # The PIN provider leaves the state, not the account; no import block is left.
        here_text = (EDGE / "console-edge.tf").read_text(encoding="utf-8")
        self.assertNotIn("import {", here_text)
        self.assertIn("removed {\n  from = cloudflare_zero_trust_access_identity_provider.console_pin\n  lifecycle {\n    destroy = false", here_text)
        self.assertEqual(set(here["cloudflare_zero_trust_access_identity_provider"]), {"console_zitadel"})

    def test_the_application_and_its_policy_are_never_destroyed(self) -> None:
        app = body("cloudflare_zero_trust_access_application.console", EDGE)
        policy = body("cloudflare_zero_trust_access_policy.console", EDGE)
        self.assertNotIn("ignore_changes", policy["lifecycle"][0])
        # Neither it nor the application is destroyed.
        self.assertIs(policy["lifecycle"][0]["prevent_destroy"], True)
        self.assertIs(app["lifecycle"][0]["prevent_destroy"], True)
        organization = body("cloudflare_zero_trust_organization.console", EDGE)
        self.assertEqual(organization["lifecycle"][0]["ignore_changes"], ["${auth_domain}"])

    def test_anyone_opens_gongzzang(self) -> None:
        self.assertNotIn("gongzzang", aws_stack.stack(EDGE)["resource"]["cloudflare_zero_trust_access_application"])

    def test_the_web_counts_by_the_address_the_front_says(self) -> None:
        # Nothing but the front reaches the web on it: the zone's custom rules (infra/cdn/tests).
        web = (PLATFORM / "infra" / "aws" / "gongzzang.tf").read_text(encoding="utf-8")
        self.assertRegex(web, r'"VIEWER_ADDRESS_HEADER", value = .*visitor_rate_limit\.viewer_address_header')


class TheIdentityProvidersMailDomain(unittest.TestCase):
    """W130c (coordinator 2026-12-10): SES's domain identity and its verifying records in one stack, no hand step."""

    def test_easy_dkim_and_the_mail_from_records_are_written_with_the_identity(self) -> None:
        dkim = body("cloudflare_dns_record.dkim", EDGE)
        self.assertEqual((dkim["count"], dkim["type"], dkim["proxied"]), (3, "CNAME", False))
        self.assertIn(".dkim.amazonses.com", dkim["content"])
        # The apex SPF and the DMARC record are the mailbox provider's: never written here.
        mail = (EDGE / "mail.tf").read_text(encoding="utf-8")
        self.assertNotIn("_dmarc", mail.split("locals {", 1)[1])
        smtp = json.loads(CONTRACT.read_text(encoding="utf-8"))["identity"]["smtp"]
        self.assertEqual((smtp["port"], smtp["sender_address"].split("@")[1]), (587, smtp["domain"]))


class TheLoadTestSkipsTheLoginLimitForItsRunAlone(unittest.TestCase):
    """Coordinator 2026-12-19 (round 2, slice B): the login flow's requests leave from the NAT's fixed address, which
    the zone's custom rules let skip the rate limiting phase on the issuer's host, only while the contract's switch
    is set and only until its time (contract identity.rate_limit_reason)."""

    def test_the_switch_is_off_or_ends_within_hours(self) -> None:
        # A switch left on fails every push once its time has passed, until the commit that sets it back to null.
        until = json.loads(CONTRACT.read_text(encoding="utf-8"))["identity"]["rate_limit"]["load_test_exempt_until_unix"]
        if until is not None:
            left = until - time.time()
            self.assertGreater(left, 0, "the load test's run is over: set identity.rate_limit.load_test_exempt_until_unix back to null")
            self.assertLessEqual(left, 12 * 3600, "a run's exemption ends within 12 hours")

    def test_the_rule_skips_the_rate_limit_phase_for_the_way_out_on_the_issuer_until_its_time(self) -> None:
        cdn = PLATFORM / "infra" / "cdn"
        rule = (cdn / "identity-load-test.tf").read_text(encoding="utf-8")
        self.assertIn('expression        = "(http.host eq \\"${local.issuer_host}\\" and ip.src eq ${local.platform.network.egress.address} and http.request.timestamp.sec lt ${until})"', rule)
        self.assertIn('action            = "skip"', rule)
        self.assertIn('action_parameters = { phases = ["http_ratelimit"] }', rule)
        self.assertIn("for until in(local.load_exempt_until == null ? [] : [local.load_exempt_until])", rule)
        # The zone's one custom rules entry point carries it before the photo rule.
        ruleset = body("cloudflare_ruleset.photo_widths", cdn)
        self.assertEqual(ruleset["phase"], "http_request_firewall_custom")
        self.assertTrue(ruleset["rules"].startswith("${concat(local.identity_load_test_rules, ["), ruleset["rules"])
        # The issuer's zone is the zone the rule is in, and the address is the NAT's.
        issuer = json.loads((PLATFORM.parent / "identity-platform" / "config" / "identity-runtime-endpoints.contract.json").read_text(encoding="utf-8"))
        front = json.loads((PLATFORM / "config" / "cdn-front-door.contract.json").read_text(encoding="utf-8"))
        self.assertTrue(issuer["public_issuer"]["host"].endswith("." + front["zone"]))
        self.assertIn("output \"nat_public_ip\"", (PLATFORM / "infra" / "aws-base" / "nat.tf").read_text(encoding="utf-8"))


class ATunnelBehindAccessChecksItsToken(unittest.TestCase):
    def test_every_access_hostname_s_route_requires_that_application_s_token(self) -> None:
        guarded = [name for name in aws_stack.stack(EDGE)["resource"]["cloudflare_zero_trust_access_application"]]
        self.assertGreaterEqual(len(guarded), 4)
        for name in guarded:
            with self.subTest(name):
                ingress = body(f"cloudflare_zero_trust_tunnel_cloudflared_config.{name}", EDGE)["config"]["ingress"]
                for rule in ingress[:-1]:
                    access = rule["origin_request"]["access"]
                    self.assertIs(access["required"], True)
                    self.assertEqual(access["aud_tag"], [f"${{cloudflare_zero_trust_access_application.{name}.aud}}"])


if __name__ == "__main__":
    unittest.main()


class TheConsoleTunnelsTokenIsKeptForTheStaffTask(unittest.TestCase):
    def test_the_token_is_this_stack_s_own_console_tunnel_s_and_goes_only_to_the_staff_secret(self) -> None:
        # W130c adopted the console tunnel into this stack (console-edge.tf); W142b deleted the host's edge stack, so the
        # token is read from the tunnel this stack manages, never by name a second time.
        self.assertEqual(body("data.cloudflare_zero_trust_tunnel_cloudflared_token.console", EDGE)["tunnel_id"],
                         "${cloudflare_zero_trust_tunnel_cloudflared.console.id}")
        self.assertFalse((PLATFORM / "infra" / "edge").exists())
        self.assertEqual(body("aws_secretsmanager_secret.staff_tunnel", EDGE)["name"], "${local.platform.staff.tunnel_secret}")
        version = body("aws_secretsmanager_secret_version.staff_tunnel", EDGE)
        self.assertEqual(version["secret_string_wo"], "${data.cloudflare_zero_trust_tunnel_cloudflared_token.console.token}")
        self.assertNotIn("resource \"cloudflare_zero_trust_tunnel_cloudflared\" \"console\"",
                         (EDGE / "main.tf").read_text(encoding="utf-8"))


class TheListingTunnelsTokenIsWrittenOnly(unittest.TestCase):
    def test_the_secret_holds_the_tunnel_s_token_alone_write_only(self) -> None:
        version = body("aws_secretsmanager_secret_version.listing_api_edge", EDGE)
        self.assertEqual(body("aws_secretsmanager_secret.listing_api_edge", EDGE)["name"], "${local.listing_api.edge_secret}")
        self.assertNotIn("secret_string", version)
        self.assertRegex(version["secret_string_wo"], r"^\$\{jsonencode\(\{\s*tunnel_token\s*=\s*data\.cloudflare_zero_trust_tunnel_cloudflared_token\.listing_api\.token\s*\}\)\}$")


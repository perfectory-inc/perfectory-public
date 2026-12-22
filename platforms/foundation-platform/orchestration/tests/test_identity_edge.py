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
import shutil
import subprocess
import time
import unittest

import aws_stack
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
        # Login V2's paths first, to its own container; then every public path to Zitadel.
        self.assertEqual([rule.get("path") for rule in ingress[:-1]], ["${local.login_path}", "${local.public_path}"])
        self.assertIn("local.identity.service.login_port", ingress[0]["service"])
        self.assertIn(self.identity["service"]["login_path"], self.identity["public_paths"])
        rendered = (EDGE / "main.tf").read_text(encoding="utf-8")
        self.assertIn("local.identity.public_paths", rendered)
        self.assertIn("login_path = \"^${replace(local.identity.service.login_path, \".\", \"\\\\.\")}${local.safe_rest}\"",
                      rendered)

    def test_no_administrative_prefix_is_public(self) -> None:
        paths = self.identity["public_paths"]
        self.assertTrue(paths)
        for path in paths:
            self.assertTrue(path.startswith("/"), path)
            for administrative in ADMINISTRATIVE:
                self.assertFalse(path.startswith(administrative) or administrative.startswith(path), (path, administrative))

    def test_every_public_path_is_rate_limited_but_those_that_take_no_password(self) -> None:
        self.assertEqual(self.identity["rate_limit"]["uncounted"],
                         ["/.well-known/", "/assets/v1/", self.identity["service"]["login_path"] + "/_next/"])
        self.assertEqual(body("local.limited_paths", EDGE), "(${local.path_in.counted}) and not (${local.path_in.uncounted})")
        self.assertIn("counted = concat(local.identity.public_paths, [local.identity.mail_links.path]), uncounted = local.identity.rate_limit.uncounted",
                      body("local.path_in", EDGE))
        self.assertEqual(body("cloudflare_ruleset.identity_rate_limit", EDGE)["rules"][0]["expression"], "${local.limited_paths}")

    def test_the_old_login_pages_are_closed(self) -> None:
        self.assertFalse([path for path in self.identity["public_paths"] if "/ui/login/".startswith(path)])

    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_a_link_zitadel_mails_to_an_old_page_opens_the_new_one(self) -> None:
        route = body("cloudflare_workers_route.login_links", EDGE)
        self.assertEqual(route["pattern"], "${local.hostname}${local.identity.mail_links.path}*")
        self.assertIn(f'const NEW = "{self.identity["service"]["login_path"]}";', (EDGE / "login-links.mjs").read_text(encoding="utf-8"))
        run = subprocess.run(["node", "--test", str(EDGE / "login-links.test.mjs")], capture_output=True, encoding="utf-8", check=False)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_the_regular_expression_admits_the_prefixes_and_no_way_past_them(self) -> None:
        # The expression the stack renders (main.tf local.public_path), built the same way: the prefixes with their dots
        # escaped, then any path that holds no `..`, `%` or backslash (W130 security review: dot segments and encoded
        # slashes must not reach past a prefix).
        prefixes = "|".join(path.replace(".", r"\.") for path in self.identity["public_paths"])
        tail = r"(?:[^.%\\]|\.[^.%\\])*\.?$"
        expression = re.compile("^(?:" + prefixes + ")" + tail)
        # main.tf writes each regex backslash twice (an HCL string).
        rendered = (EDGE / "main.tf").read_text(encoding="utf-8")
        self.assertIn(tail.replace("\\", "\\\\"), rendered)
        for path in ("/oauth/v2/token", "/oauth/v2/keys", "/.well-known/openid-configuration", "/ui/v2/login/loginname",
                     "/oidc/v1/userinfo", "/assets/v1/org/policy/label/logo.png", "/ui/v2/login/_next/static/x.js"):
            self.assertTrue(expression.match(path), path)
        for path in ("/management/v1/orgs/me", "/admin/v1/instances", "/ui/console/", "/xwell-known/x",
                     "/zitadel.user.v2.UserService/X", "/oauth/v2/../../management/v1/orgs/me", "/ui/v2/login/..",
                     "/ui/login/login", "/ui/login/register/org",
                     "/oauth/v2/%2e%2e/management/v1", "/oauth/v2/..%2fmanagement", r"/ui/v2/login\..\admin",
                     "/oauth/v2/%2F..%2Fadmin"):
            self.assertFalse(expression.match(path), path)


class EveryApiPathPassesItsTunnel(unittest.TestCase):
    def test_each_openapi_path_is_admitted_by_the_route_its_edge_builds(self) -> None:
        # A first segment with a hyphen (sign-in, brokerage-invites) was once cut at the hyphen and answered 404.
        for edge, document in (("member", "member"), ("listing", "listing"), ("data", "data")):
            rendered = (EDGE / f"{edge}-api-edge.tf").read_text(encoding="utf-8")
            segment = re.search(r'regex\("(\^/v1/\([^"]+\))", path\)\[0\]', rendered)
            self.assertIsNotNone(segment, edge)
            paths = json.loads((PLATFORM / "generated" / "openapi" / f"{document}.v1.json").read_text(encoding="utf-8"))["paths"]
            routes = sorted({re.match(segment.group(1), path).group(1) for path in paths})
            tunnel = re.compile("^/v1/(" + "|".join(routes) + ")([/:].*)?$")
            for path in paths:
                self.assertTrue(tunnel.match(path), (edge, path))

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

    def test_staff_sign_in_at_the_zitadel_and_only_its_logins_are_let_in(self) -> None:
        idp = body("cloudflare_zero_trust_access_identity_provider.console_zitadel", EDGE)
        self.assertEqual(idp["type"], "oidc")
        config = idp["config"]
        self.assertEqual((config["client_id"], config["client_secret"]),
                         ("${local.access_client.client_id}", "${local.access_client.client_secret}"))
        self.assertEqual([config[key] for key in ("auth_url", "token_url", "certs_url")],
                         [f"${{local.zitadel}}/oauth/v2/{end}" for end in ("authorize", "token", "keys")])
        self.assertIs(config["pkce_enabled"], True)
        # The endpoints are public through the identity tunnel.
        self.assertIn("/oauth/v2/", json.loads(CONTRACT.read_text(encoding="utf-8"))["identity"]["public_paths"])
        self.assertEqual(body("data.aws_secretsmanager_secret_version.access_client", EDGE)["secret_id"],
                         "${local.platform.staff.access.client_secret}")
        zitadel = "${cloudflare_zero_trust_access_identity_provider.console_zitadel.id}"
        self.assertEqual(body("cloudflare_zero_trust_access_policy.console", EDGE)["include"], [{"login_method": {"id": zitadel}}])
        self.assertEqual(body("cloudflare_zero_trust_access_application.console", EDGE)["allowed_idps"], [zitadel])

    def test_the_application_and_the_tunnel_keep_their_names(self) -> None:
        app = body("cloudflare_zero_trust_access_application.console", EDGE)
        self.assertEqual((app["name"], app["domain"]), ("dawneer", "${local.console_host}"))
        self.assertEqual(body("cloudflare_zero_trust_tunnel_cloudflared.console", EDGE)["name"],
                         "${local.platform.staff.console_tunnel}")
        policy = body("cloudflare_zero_trust_access_policy.console", EDGE)
        self.assertNotIn("ignore_changes", policy["lifecycle"][0])
        # Neither it nor the application is destroyed.
        self.assertIs(policy["lifecycle"][0]["prevent_destroy"], True)
        self.assertIs(app["lifecycle"][0]["prevent_destroy"], True)
        organization = body("cloudflare_zero_trust_organization.console", EDGE)
        self.assertEqual(organization["lifecycle"][0]["ignore_changes"], ["${auth_domain}"])
        # Never a provider default: true denies every hostname no Access application matches.
        self.assertIs(organization["deny_unmatched_requests"], False)

    def test_gongzzang_answers_only_behind_the_staff_access_until_launch(self) -> None:
        app = body("cloudflare_zero_trust_access_application.gongzzang", EDGE)
        self.assertEqual(app["domain"], "${local.gongzzang_hostname}")
        self.assertEqual(app["policies"], [{"id": "${cloudflare_zero_trust_access_policy.console.id}", "precedence": 1},
                                           {"id": "${cloudflare_zero_trust_access_policy.gongzzang_load.id}", "precedence": 2}])
        # The load test's one other way in: its own service token, no person.
        load = body("cloudflare_zero_trust_access_policy.gongzzang_load", EDGE)
        self.assertEqual((load["decision"], load["include"]),
                         ("non_identity", [{"service_token": {"token_id": "${cloudflare_zero_trust_access_service_token.gongzzang_load.id}"}}]))
        self.assertEqual(body("aws_secretsmanager_secret.gongzzang_load_access", EDGE)["name"], "${local.gongzzang.load_access_secret}")
        self.assertEqual(body("cloudflare_dns_record.gongzzang", EDGE)["depends_on"],
                         ["${cloudflare_zero_trust_access_application.gongzzang}"])



class TheIdentityProvidersMailDomain(unittest.TestCase):
    """W130c (coordinator 2026-12-10): SES's domain identity and its verifying records in one stack, no hand step."""

    def test_easy_dkim_and_the_mail_from_records_are_written_with_the_identity(self) -> None:
        self.assertEqual(body("aws_sesv2_email_identity.mail", EDGE)["email_identity"], "${local.smtp.domain}")
        dkim = body("cloudflare_dns_record.dkim", EDGE)
        self.assertEqual((dkim["count"], dkim["type"], dkim["proxied"]), (3, "CNAME", False))
        self.assertIn(".dkim.amazonses.com", dkim["content"])
        self.assertEqual(body("cloudflare_dns_record.mail_from_mx", EDGE)["content"], "feedback-smtp.${local.platform.region}.amazonses.com")
        self.assertIn("include:amazonses.com", body("cloudflare_dns_record.mail_from_spf", EDGE)["content"])
        # The apex SPF and the DMARC record are the mailbox provider's: never written here.
        mail = (EDGE / "mail.tf").read_text(encoding="utf-8")
        self.assertNotIn("_dmarc", mail.split("locals {", 1)[1])
        smtp = json.loads(CONTRACT.read_text(encoding="utf-8"))["identity"]["smtp"]
        self.assertEqual((smtp["port"], smtp["sender_address"].split("@")[1]), (587, smtp["domain"]))

    def test_gongzzang_s_mail_waits_for_its_zone_and_then_comes_verified_and_aligned_at_once(self) -> None:
        # Owner 2026-12-21: gongzzang.com's zone is made on launch day; before its id is a contract zone nothing is planned.
        contract = json.loads(CONTRACT.read_text(encoding="utf-8"))
        mail = contract["gongzzang_app"]["mail"]
        self.assertNotIn(mail["zone"], contract["ci"]["cloudflare"]["zones"])
        self.assertTrue(mail["domain"].endswith("." + mail["zone"]) and mail["reply_to"].endswith("@" + mail["zone"]))
        self.assertTrue(mail["dmarc"].startswith("v=DMARC1; p="))
        names = ["aws_sesv2_email_identity.gongzzang_mail", "aws_sesv2_email_identity_mail_from_attributes.gongzzang_mail",
                 "cloudflare_dns_record.gongzzang_mail_from_mx", "cloudflare_dns_record.gongzzang_mail_from_spf",
                 "cloudflare_dns_record.gongzzang_mail_dmarc"]
        for name in names:
            self.assertEqual(body(name, EDGE)["count"], "${local.gongzzang_mail_ready ? 1 : 0}", name)
        dkim = body("cloudflare_dns_record.gongzzang_mail_dkim", EDGE)
        self.assertEqual((dkim["count"], dkim["type"], dkim["proxied"]), ("${local.gongzzang_mail_ready ? 3 : 0}", "CNAME", False))
        self.assertEqual(body("cloudflare_dns_record.gongzzang_mail_dmarc", EDGE)["name"], "_dmarc.${local.gongzzang_mail.domain}")
        self.assertIn("include:amazonses.com", body("cloudflare_dns_record.gongzzang_mail_from_spf", EDGE)["content"])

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
        self.assertGreaterEqual(len(guarded), 5)
        for name in guarded:
            with self.subTest(name):
                ingress = body(f"cloudflare_zero_trust_tunnel_cloudflared_config.{name}", EDGE)["config"]["ingress"]
                for rule in ingress[:-1]:
                    access = rule["origin_request"]["access"]
                    self.assertIs(access["required"], True)
                    self.assertEqual(access["aud_tag"], [f"${{cloudflare_zero_trust_access_application.{name}.aud}}"])


if __name__ == "__main__":
    unittest.main()


class CloudflareTellsTheAlarmChannelWhatOnlyItSees(unittest.TestCase):
    def test_every_alert_goes_to_the_channel_s_webhook_and_every_tunnel_is_watched(self) -> None:
        self.assertEqual(body("cloudflare_notification_policy_webhooks.slack", EDGE)["url"], "${var.slack_webhook_url}")
        policy = body("cloudflare_notification_policy.slack", EDGE)
        self.assertEqual(policy["mechanisms"], {"webhooks": [{"id": "${cloudflare_notification_policy_webhooks.slack.id}"}]})
        alerts = body("local.cloudflare_alerts", EDGE)
        self.assertIsNone(alerts["tunnel_health_event"]["filters"], "a filter would leave a new tunnel unwatched")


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


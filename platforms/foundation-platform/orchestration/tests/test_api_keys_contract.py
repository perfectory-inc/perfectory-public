"""The one key ledger (config/api-keys.contract.json, root ADR-0655 decision 6).

What failing this prevents: a second place that issues or checks keys; a key holding a scope no one declared, or
customers:read without the recipient it is bound to (root ADR-0664 §6); a secret key's value, rather than its hash,
reaching the edge; a revoked key still let through.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

import aws_stack
from aws_stack import body

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
LEDGER = json.loads((PLATFORM / "config" / "api-keys.contract.json").read_text(encoding="utf-8"))
EDGE = PLATFORM / "infra" / "identity-edge"
WORKER = (EDGE / "api-edge.mjs").read_text(encoding="utf-8")


def problems(ledger) -> list[str]:
    """What is wrong with a ledger: its keys' shapes against its scopes and tiers."""
    found = []
    for name, key in ledger["keys"].items():
        if not re.fullmatch(r"[a-z0-9][a-z0-9-]{1,62}", name):
            found.append(f"{name}: an id is lowercase letters, digits and dashes")
        if key.get("status") not in ("active", "revoked") or not key.get("reason"):
            found.append(f"{name}: a status (active or revoked) and a reason")
        if not key.get("scopes") or set(key["scopes"]) - set(ledger["scopes"]):
            found.append(f"{name}: scopes from the ledger's scopes")
        if ("customers:read" in key.get("scopes", [])) != bool(key.get("recipient")):
            found.append(f"{name}: customers:read and a recipient go together")
        if key.get("kind") == "secret":
            if key.get("tier") not in ledger["tiers"] or {"value", "origins"} & key.keys():
                found.append(f"{name}: a secret key has a tier and no value or origins (AWS makes the value)")
        elif key.get("kind") == "public":
            if not key.get("value") or not key.get("origins") or "tier" in key or key.get("recipient"):
                found.append(f"{name}: a public key has its value and origins, and no tier or recipient")
            if any(not origin.startswith("https://") for origin in key.get("origins", [])):
                found.append(f"{name}: an origin is an https:// address")
        else:
            found.append(f"{name}: kind is secret or public")
    return found


class TheLedger(unittest.TestCase):
    def test_the_ledger_holds_its_rules(self) -> None:
        self.assertEqual(problems(LEDGER), [])
        for name, tier in LEDGER["tiers"].items():
            self.assertTrue(0 < tier["rate_per_second"] <= tier["burst"] and tier["quota_per_month"] > 0, name)
        self.assertTrue(LEDGER["ssm_path"].startswith("/perfectory-platform/") and LEDGER["ssm_path"].endswith("/"))

    def test_a_bad_key_is_caught(self) -> None:
        ledger = {**LEDGER, "keys": {
            "synthetic-crm": {"kind": "secret", "tier": "partner", "scopes": ["customers:read"], "status": "active",
                              "reason": "x"},
            "synthetic-web": {"kind": "public", "value": "pk", "origins": ["http://web.example.test"],
                              "scopes": ["everything"], "status": "active", "reason": "x"},
        }}
        found = problems(ledger)
        self.assertTrue(any("recipient" in one for one in found), found)
        self.assertTrue(any("scopes from" in one for one in found), found)
        self.assertTrue(any("https://" in one for one in found), found)

    def test_the_worker_reads_the_ledgers_header_and_both_key_lists(self) -> None:
        self.assertIn(f'const KEY_HEADER = "{LEDGER["header"]}";', WORKER)
        bindings = {binding["name"] for binding in body("cloudflare_workers_script.api_edge", EDGE)["bindings"]}
        self.assertLessEqual({"ROUTES", "SECRET_KEYS", "PUBLIC_KEYS"}, bindings)


class TheSecretKeysWayIn(unittest.TestCase):
    def test_each_secret_key_has_its_plan_and_only_its_hash_leaves(self) -> None:
        resources = aws_stack.stack()["resource"]
        self.assertEqual(resources["aws_api_gateway_method"]["keys_proxy"]["api_key_required"], True)
        integration = resources["aws_api_gateway_integration"]["keys_proxy"]
        self.assertEqual(integration["uri"], "https://${local.contract.api_edge.hostname}/{proxy}")
        self.assertIn("integration.request.header.${local.api_keys.header}", integration["request_parameters"])
        key = resources["aws_api_gateway_api_key"]["keys"]
        self.assertEqual(key["enabled"], '${each.value.status == "active"}')
        self.assertNotIn("value", key)
        stored = resources["aws_ssm_parameter"]["api_key_hashes"]
        self.assertEqual(stored["value"], "${sha256(aws_api_gateway_api_key.keys[each.key].value)}")
        self.assertEqual(stored["type"], "String")
        plan_key = resources["aws_api_gateway_usage_plan_key"]["keys"]
        self.assertEqual(plan_key["usage_plan_id"], "${aws_api_gateway_usage_plan.keys[each.value.tier].id}")

    def test_the_edge_takes_active_keys_by_hash_and_scopes_from_the_documents(self) -> None:
        edge = (EDGE / "api-edge.tf").read_text(encoding="utf-8")
        self.assertIn('data "aws_ssm_parameters_by_path" "api_key_hashes"', edge)
        self.assertIn('if try(local.api_ledger.keys[basename(name)].status, "") == "active"', edge)
        self.assertIn('if key.kind == "public" && key.status == "active"', edge)
        self.assertIn("requirement[local.api_ledger.security_scheme]", edge)
        # An operation without its own security takes the document's, as OpenAPI reads it: never open by omission.
        self.assertNotIn("try(operation.security, [])", edge)
        self.assertEqual(edge.count("try(operation.security, try(document.security, []))"), 2)


if __name__ == "__main__":
    unittest.main()

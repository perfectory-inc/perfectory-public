"""The one key ledger (config/api-keys.contract.json).

What failing this prevents: a second place that issues or checks keys; a key holding a scope no one declared, or
customers:read without the recipient it is bound to; a key's value, rather than its hash, reaching the edge; a revoked key
still let through; and a partner that skips its monthly quota by calling the edge itself.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

import aws_stack
from aws_stack import body, statements

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
LEDGER = json.loads((PLATFORM / "config" / "api-keys.contract.json").read_text(encoding="utf-8"))
EDGE = PLATFORM / "infra" / "identity-edge"
CI = PLATFORM / "infra" / "aws-ci"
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
        if key.get("tier") not in ledger["tiers"]:
            found.append(f"{name}: a tier of the ledger")
        if set(key) - {"tier", "scopes", "recipient", "status", "reason"}:
            found.append(f"{name}: no other field, its value least of all")
    return found


class TheLedger(unittest.TestCase):
    def test_the_ledger_holds_its_rules(self) -> None:
        self.assertEqual(problems(LEDGER), [])
        for name, tier in LEDGER["tiers"].items():
            self.assertTrue(0 < tier["rate_per_second"] <= tier["burst"] and tier["quota_per_month"] > 0, name)
        self.assertTrue(LEDGER["ssm_path"].startswith("/perfectory-platform/") and LEDGER["ssm_path"].endswith("/"))

    def test_a_bad_key_is_caught(self) -> None:
        good = {"tier": "partner", "scopes": ["public:read"], "status": "active", "reason": "x"}
        self.assertEqual(problems({**LEDGER, "keys": {"synthetic-partner": good}}), [])
        for bad in ({"scopes": ["customers:read"]}, {"scopes": ["everything"]}, {"tier": "free"}, {"value": "sk"},
                    {"status": "off"}, {"recipient": "synthetic-office"}):
            self.assertTrue(problems({**LEDGER, "keys": {"synthetic-partner": {**good, **bad}}}), bad)

    def test_a_scope_an_operation_asks_is_the_ledger_s(self) -> None:
        for document in aws_stack.contract()["api_edge"]["apis"].values():
            described = json.loads((PLATFORM / document).read_text(encoding="utf-8"))
            for route, operations in described["paths"].items():
                for operation in (each for each in operations.values() if isinstance(each, dict)):
                    for requirement in operation.get("security", described.get("security", [])):
                        self.assertLessEqual(set(requirement.get(LEDGER["security_scheme"], [])), set(LEDGER["scopes"]), route)


class OnlyThroughTheGateway(unittest.TestCase):
    def test_the_gateway_counts_each_key_and_adds_the_id_the_edge_asks_for(self) -> None:
        resources = aws_stack.stack()["resource"]
        self.assertEqual(resources["aws_api_gateway_method"]["keys_proxy"]["api_key_required"], True)
        integration = resources["aws_api_gateway_integration"]["keys_proxy"]
        self.assertEqual(integration["uri"], "https://${local.contract.api_edge.hostname}/{proxy}")
        self.assertEqual(integration["request_parameters"]["integration.request.header.${local.api_keys.id_header}"],
                         "context.identity.apiKeyId")
        self.assertEqual(resources["aws_api_gateway_usage_plan_key"]["keys"]["usage_plan_id"],
                         "${aws_api_gateway_usage_plan.keys[each.value.tier].id}")
        for name, field in (("KEY_HEADER", "header"), ("KEY_ID_HEADER", "id_header")):
            self.assertIn(f'const {name} = "{LEDGER[field]}";', WORKER)

    def test_only_a_hash_leaves_the_stack_and_a_revoked_key_is_off(self) -> None:
        resources = aws_stack.stack()["resource"]
        key = resources["aws_api_gateway_api_key"]["keys"]
        self.assertEqual(key["enabled"], '${each.value.status == "active"}')
        self.assertNotIn("value", key)
        stored = resources["aws_ssm_parameter"]["api_key_hashes"]
        self.assertEqual(stored["value"].count("aws_api_gateway_api_key.keys[each.key].value"), 1)
        self.assertIn("sha256(aws_api_gateway_api_key.keys[each.key].value)", stored["value"])
        self.assertEqual(body("data.aws_ssm_parameter.api_keys", EDGE)["for_each"],
                         '${{ for id, key in local.api_ledger.keys : id => key if key.status == "active" }}')

    def test_an_operation_that_names_no_security_takes_its_document_s(self) -> None:
        # As OpenAPI reads it: never open by omission.
        edge = (EDGE / "api-edge.tf").read_text(encoding="utf-8")
        self.assertIn('try(operation.security, jsondecode(file("${path.module}/../../${document}")).security, [])', edge)

    def test_the_edge_apply_reads_the_hashes_and_writes_none(self) -> None:
        hashes = statements("data.aws_iam_policy_document.cloudflare", CI)["ReadTheKeyHashes"]
        self.assertEqual(hashes["actions"], ["ssm:GetParameter"])
        self.assertIn("api-keys.contract.json", hashes["resources"][0])
        self.assertEqual(body("data.aws_ssm_parameter.api_keys", EDGE)["name"], "${local.api_ledger.ssm_path}${each.key}")


if __name__ == "__main__":
    unittest.main()

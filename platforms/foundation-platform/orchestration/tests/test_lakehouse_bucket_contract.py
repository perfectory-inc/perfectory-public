"""The lakehouse bucket's lifecycle list (config/lakehouse-bucket.contract.json, root ADR-0634 §8).

infra/lakehouse-bucket applies the list whole, so a wrong rule deletes data within a day: no delete rule
may reach a store that is kept (Bronze, the tables, the evidence, the photo and document originals), and
an area that declares an expiry has its rule.
"""

from __future__ import annotations

import json
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
CONTRACT = json.loads((ROOT / "config" / "lakehouse-bucket.contract.json").read_text(encoding="utf-8"))
NAMING = json.loads((ROOT / "config" / "naming.contract.json").read_text(encoding="utf-8"))
R2 = json.loads((ROOT / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
BUCKET = R2["connections"]["lakehouse"]["expected_values"]["FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET"]
RULES = CONTRACT["lifecycle"]["rules"]
LOCK = json.loads((ROOT / "infra" / "cloudflare" / f"{BUCKET}.bucket-lock.json").read_text(encoding="utf-8"))
# Root ADR-0634: the photo ladders are derived and deleted; every other form of a kept area is kept.
DERIVED_FORMS = {("media", "rendition")}


def kept_heads() -> list[str]:
    """The fixed head of every kept form of the bucket's live canonical areas (the area's prefix when it
    names no forms)."""
    heads = []
    for name, area in NAMING["areas"].items():
        if area.get("bucket") != BUCKET or area.get("class") != "canonical" or area.get("status") != "live":
            continue
        forms = area.get("forms") or {"": area["prefix"]}
        heads += [form.split("{", 1)[0] for form_name, form in forms.items() if (name, form_name) not in DERIVED_FORMS]
    return heads


class LifecycleList(unittest.TestCase):
    def test_every_rule_has_one_name_and_one_action(self):
        ids = [rule["id"] for rule in RULES]
        self.assertEqual(len(ids), len(set(ids)))
        for rule in RULES:
            actions = {"delete_after_seconds", "abort_multipart_uploads_after_seconds"} & rule.keys()
            self.assertEqual(len(actions), 1, rule["id"])
            self.assertTrue(rule["reason"], rule["id"])
            if "delete_after_seconds" in rule:
                self.assertTrue(rule["prefix"].endswith("/"), f"{rule['id']}: a delete rule names a whole folder")

    def test_the_rules_go_out_in_id_order_and_ids_sort_one_way(self):
        # The API answers the rules sorted by id and the provider compares them by position
        # (cloudflare/terraform-provider-cloudflare#7506): any other order is a change in every plan. Whether the API
        # sorts with case is not documented, so no two ids may sort differently with and without it.
        ids = [rule["id"] for rule in RULES]
        self.assertEqual(sorted(ids), sorted(ids, key=str.lower))
        text = (ROOT / "infra" / "lakehouse-bucket" / "main.tf").read_text(encoding="utf-8")
        self.assertIn("sort([for rule in local.contract.lifecycle.rules : rule.id])", text)

    def test_no_delete_rule_reaches_a_kept_store(self):
        heads = kept_heads()
        self.assertIn("media/display/sha256/", heads)
        for rule in RULES:
            if "delete_after_seconds" not in rule:
                continue
            for head in heads:
                self.assertFalse(rule["prefix"].startswith(head) or head.startswith(rule["prefix"]),
                                 f"{rule['id']} would delete under {head}")

    def test_an_area_that_declares_an_expiry_has_its_rule(self):
        deletes = {rule["prefix"]: rule["delete_after_seconds"] for rule in RULES if "delete_after_seconds" in rule}
        for name, area in NAMING["areas"].items():
            if area.get("bucket") == BUCKET and "expiry_days" in area:
                self.assertEqual(deletes.get(area["prefix"]), area["expiry_days"] * 86400, name)


class BucketLock(unittest.TestCase):
    def test_bronze_is_locked_and_the_stack_applies_the_recorded_lock(self):
        # The stack puts the lock whole, so the recorded file is what the bucket holds after an apply.
        bronze = [rule for rule in LOCK["rules"] if rule["prefix"] == "bronze/" and rule["enabled"]]
        self.assertEqual(len(bronze), 1)
        # The owner's rule: Bronze is never deleted or overwritten, by anyone, ever.
        self.assertEqual(bronze[0]["condition"], {"type": "Indefinite"})
        stack = (ROOT / "infra" / "lakehouse-bucket" / "main.tf").read_text(encoding="utf-8")
        self.assertIn('resource "cloudflare_r2_bucket_lock" "lakehouse"', stack)
        self.assertIn("${local.bucket}.bucket-lock.json", stack)


class TheRetiredBackupBucketAlone(unittest.TestCase):
    def test_the_expire_everything_rule_can_reach_only_the_retired_host_s_backup_bucket(self):
        # The stack names it by purpose; one bucket has it, and it is neither the lakehouse nor any data bucket.
        recovery = [name for name, bucket in NAMING["buckets"].items() if bucket["purpose"] == "postgres-recovery"]
        self.assertEqual(recovery, ["foundation-platform-postgres-recovery-prod"])
        self.assertNotEqual(recovery[0], BUCKET)
        stack = (ROOT / "infra" / "lakehouse-bucket" / "recovery-bucket.tf").read_text(encoding="utf-8")
        self.assertIn('if bucket.purpose == "postgres-recovery"', stack)
        self.assertEqual(stack.count("bucket_name = cloudflare_r2_bucket.recovery.name"), 2)


if __name__ == "__main__":
    unittest.main()

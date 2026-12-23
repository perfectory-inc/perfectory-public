"""The members' data keys (contract member_api.contact_keys), the canary member and the import's one switch.

What failing this prevents: a role besides the erasure run's deleting members' keys (a contact lost for good), a key
kept in a database backup (crypto-shredding undone), the canary's id differing between the contract and the store (the
restore check opening nobody, or the filters leaving a real member out), or the import's token gone while its role still
holds the members' keys or the collect lane still hands it the old members' database.
"""

import json
import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
AWS = PLATFORM / "infra" / "aws"
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
MIGRATIONS = sorted((PLATFORM / "migrations").glob("*.sql"))


def text(path):
    return path.read_text(encoding="utf-8")


class TheKeys(unittest.TestCase):
    def test_only_the_key_file_names_the_bucket(self):
        naming = {path.name for path in AWS.glob("*.tf") if "aws_s3_bucket.member_keys" in text(path)}
        self.assertEqual(naming, {"member-keys.tf"})

    def test_only_the_erasure_run_deletes_a_key(self):
        keys = text(AWS / "member-keys.tf")
        self.assertEqual(keys.count("s3:Delete"), 1, "one delete, the erasure run's")
        shred = re.search(r'data "aws_iam_policy_document" "member_keys_shred" \{(.*?)\n\}', keys, re.DOTALL).group(1)
        self.assertIn('"s3:DeleteObject"', shred)
        attached = re.findall(r"role\s+= aws_iam_role\.(\w+)\.id\s+policy = data\.aws_iam_policy_document\.member_keys_shred",
                              keys)
        self.assertEqual(attached, ["privacy_erase"])
        # A key is created once and never rewritten.
        self.assertRegex(keys, r'"s3:PutObject"\]\s+resources = .*?\s+condition \{\s+test\s+= "StringEquals"\s+'
                               r'variable = "s3:if-none-match"')

    def test_a_deleted_key_is_back_for_the_contracts_days_then_gone(self):
        keys = text(AWS / "member-keys.tf")
        self.assertIn('status = "Enabled"', keys)
        self.assertIn("noncurrent_days = local.contact_keys.noncurrent_days", keys)
        self.assertGreater(CONTRACT["member_api"]["contact_keys"]["noncurrent_days"], 0)

    def test_no_backup_plan_takes_the_bucket(self):
        self.assertNotIn("member_keys", text(PLATFORM / "infra" / "aws-base" / "backup.tf"))


class TheCanary(unittest.TestCase):
    def test_the_store_and_the_contract_name_one_canary(self):
        found = {match for path in MIGRATIONS
                 for match in re.findall(r"canary_id\(\) RETURNS uuid.*?'([0-9a-f-]{36})'::uuid", text(path), re.DOTALL)}
        self.assertEqual(found, {CONTRACT["member_api"]["canary"]["member_id"]})


class TheImportsOneSwitch(unittest.TestCase):
    def test_the_token_and_the_hold_on_the_keys_go_together(self):
        self.assertIsInstance(CONTRACT["member_import"]["active"], bool)
        self.assertIn('{ name = "TF_VAR_member_import", value = tostring(local.contract.member_import.active) }',
                      text(AWS / "identity-config.tf"))
        zitadel = text(PLATFORM / "infra" / "identity-zitadel" / "main.tf")
        for resource in ("zitadel_machine_user", "zitadel_org_member", "zitadel_personal_access_token"):
            body = re.search(rf'resource "{resource}" "member_import" \{{(.*?)\n\}}', zitadel, re.DOTALL).group(1)
            self.assertIn("enabled = var.member_import", body, resource)
        self.assertRegex(text(AWS / "member-keys.tf"),
                         r'resource "aws_iam_role_policy" "member_import_keys" \{\s+count\s+= local\.contract\.member_import\.active \? 1 : 0')
        self.assertIn("for_each = local.contract.member_import.active ? [\"import\"] : []", text(AWS / "member-api.tf"))
        # The lane hands its copy to the import only while it is active: its grants and the run's call.
        self.assertEqual(CONTRACT["collect"]["lanes"]["gongzzang_member_import"]["handoff"]["to"], "member_import")
        self.assertEqual(text(AWS / "collect.tf").count("!try(local.contract[each.value.handoff.to].active, true)"), 3)


if __name__ == "__main__":
    unittest.main()

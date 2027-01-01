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

from aws_stack import body, naming, reaching, statements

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


class ThePapers(unittest.TestCase):
    """A page painted over or deleted is nowhere: no version of it, in the bucket's setting or in what the CI role may
    set, and no upload left as it was past its day. What a PDF without its own Korean font is drawn with is in the image."""

    def test_the_bucket_keeps_no_version_and_no_upload_past_its_day(self):
        papers = text(AWS / "member-papers.tf")
        self.assertNotIn("aws_s3_bucket_versioning", papers)
        self.assertIn('prefix = "${local.papers.prefix}arriving/"', papers)
        self.assertIn("days = local.papers.arriving_days", papers)
        self.assertEqual(CONTRACT["member_api"]["papers"]["arriving_days"], 1)
        allowed = re.findall(r"statement \{[^{}]*?resources = \[[^\]]*local\.member_papers_bucket[^\]]*\]",
                             text(PLATFORM / "infra" / "aws-ci" / "apply.tf"))
        self.assertEqual(len(allowed), 1)
        self.assertNotIn("Versioning", allowed[0])

    def test_the_member_task_alone_reads_a_page(self):
        """S3 opens a page to whoever may read the object and open the key it is kept under."""
        policies = reaching("local.papers_arn")
        readers = {address for address in policies for each in statements(address).values()
                   if not {"s3:GetObject", "s3:GetObject*", "s3:Get*", "s3:*", "*"}.isdisjoint(each["actions"])}
        self.assertEqual(readers, {"data.aws_iam_policy_document.member_papers_use"})
        self.assertEqual(naming("data.aws_iam_policy_document.member_papers_use"), ["aws_iam_role_policy.member_api_papers"])
        self.assertEqual(body("aws_iam_role_policy.member_api_papers")["role"], "${aws_iam_role.member_api_task.id}")

        key = body("data.aws_iam_policy_document.member_contact_key")
        opens = {}
        for each in key["statement"] + [content for one in key["dynamic"]["statement"] for content in one["content"]]:
            if "kms:Decrypt" in each["actions"]:
                opens[each["sid"]] = {one["variable"]: one["values"] for one in each["condition"]}
        role = "arn:aws:iam::${local.contract.account.id}:role/"
        self.assertEqual(opens, {
            "TheMemberTaskSealsAndOpens": {"aws:PrincipalArn": ["arn:aws:iam::${local.contract.account.id}:role/${aws_iam_role.member_api_task.name}"]},
            # While the old members come over, and it reads no paper.
            "TheMemberImportSealsAndOpens": {"aws:PrincipalArn": [role + "${local.contract.member_import.task_role}"]},
            # The canary member's own key, and the bucket of the keys: neither is a paper.
            "TheRestoreCheckOpensTheCanary${statement.key}": {
                "aws:PrincipalArn": [role + "${statement.value}"],
                "kms:EncryptionContext:member_id": ["${local.member_api.canary.member_id}"]},
            "S3OpensTheCanarysObjectFor${statement.key}": {
                "aws:PrincipalArn": [role + "${statement.value}"],
                "kms:ViaService": ["s3.${local.contract.region}.amazonaws.com"],
                "kms:EncryptionContext:aws:s3:arn": ["arn:aws:s3:::${local.member_api.contact_keys.bucket}"]}})
        # The account's root administers the key and opens nothing with it.
        administers = body("local.member_key_administration")
        self.assertTrue(administers)
        for action in administers:
            self.assertNotRegex(action, r"^(\*|kms:(\*|Decrypt.*|ReEncrypt.*|Generate.*|CreateGrant))$")

    def test_the_folders_are_the_services(self):
        service = text(PLATFORM / "services" / "foundation-member-api" / "src" / "papers.rs")
        papers = text(AWS / "member-papers.tf")
        for folder in ("arriving/", "waiting/", "kept/"):
            self.assertIn(f'=> "{folder}"', service)
            self.assertIn(f"${{local.papers.prefix}}{folder}", papers)

    def test_the_image_has_the_font_a_paper_is_drawn_with(self):
        opener = text(PLATFORM / "services" / "foundation-member-api" / "src" / "papers" / "open.rs")
        font = re.search(r'KOREAN_FONT: &str = "([^"]+)";', opener).group(1)
        self.assertIn(f"COPY --from=korean-font {font} {font}\n",
                      text(PLATFORM / "orchestration" / "deploy" / "Dockerfile.aws"))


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

"""The customers' listing photos' second copy (contract customer_photos) holds together: the lane reads the photo
form's sha256/ head and copies into the bucket the contract names, which the stack versions and keeps old versions of
for the contract's days, and the lane's run role may list and add to it, create-only, never delete."""

import json
import pathlib
import unittest

from aws_stack import body, references

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
from foundation_dagster import collect_lane  # noqa: E402

CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
PHOTOS = CONTRACT["customer_photos"]
LANE = CONTRACT["collect"]["lanes"][PHOTOS["lane"]]
FORM = json.loads((PLATFORM / "config" / "naming.contract.json").read_text(encoding="utf-8"))[
    "areas"]["media"]["forms"]["listing_photo"]


class TheCopyHoldsTogether(unittest.TestCase):
    def test_the_lane_reads_the_confirmed_photos_alone(self) -> None:
        head = FORM.split("{sha256}")[0]
        self.assertEqual(LANE["read_prefixes"], [head])
        self.assertEqual(LANE["environment"]["PREFIX"], head)
        self.assertEqual(LANE["write_prefixes"], [], "it writes nothing to R2")

    def test_its_environment_points_at_the_contract_s_bucket(self) -> None:
        env = collect_lane.environment(
            {**LANE, "env_prefix": "P", "command": LANE["command"]},
            {"writer": {"access_key_id": "", "secret_access_key": "", "session_token": ""}, "bucket": "b",
             "account_id": "a"}, "url", {}, pathlib.Path("w"), "refresh")
        self.assertEqual((env["P_BUCKET"], env["P_REGION"]), (PHOTOS["copy_bucket"], CONTRACT["region"]))

    def test_the_bucket_is_versioned_and_keeps_old_versions_the_contract_s_days(self) -> None:
        self.assertEqual(body("aws_s3_bucket.customer_photos")["bucket"], "${local.contract.customer_photos.copy_bucket}")
        versioning = body("aws_s3_bucket_versioning.customer_photos")["versioning_configuration"][0]
        self.assertEqual(versioning["status"], "Enabled")
        rule = body("aws_s3_bucket_lifecycle_configuration.customer_photos")["rule"][0]
        self.assertEqual(rule["noncurrent_version_expiration"][0]["noncurrent_days"],
                         "${local.contract.customer_photos.noncurrent_days}")
        self.assertEqual(rule["expiration"], [{"expired_object_delete_marker": True}], "a current copy never expires")

    def test_the_run_role_adds_create_only_and_never_deletes(self) -> None:
        dynamic = body("data.aws_iam_policy_document.lane")["dynamic"]["statement"]
        copy = [block for block in dynamic if "local.contract.customer_photos.lane" in references(block["for_each"])]
        contents = {block["content"][0]["sid"]: block["content"][0] for block in copy}
        self.assertEqual({sid: content["actions"] for sid, content in contents.items()}, {
            "ListTheCustomerPhotoCopy": ["s3:ListBucket"],
            "AddToTheCustomerPhotoCopy": ["s3:PutObject"],
        })
        condition = contents["AddToTheCustomerPhotoCopy"]["condition"][0]
        self.assertEqual((condition["variable"], condition["values"]), ("s3:if-none-match", ["*"]))


if __name__ == "__main__":
    unittest.main()

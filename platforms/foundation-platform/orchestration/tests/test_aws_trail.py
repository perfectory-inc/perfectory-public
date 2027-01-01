"""The account's CloudTrail trail (owner 2026-12-15, W136; contract trail, infra/aws-ci-root trail.tf)."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

import aws_stack
from aws_stack import body, statements

PLATFORM = Path(__file__).resolve().parents[2]
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))


class TheTrail(unittest.TestCase):
    def test_it_records_every_management_event_of_every_region_and_the_objects_of_the_members_buckets(self) -> None:
        trail = body("aws_cloudtrail.management", ROOT_STACK)
        self.assertEqual(trail["name"], "${local.trail.name}")
        self.assertIs(trail["is_multi_region_trail"], True)
        self.assertIs(trail["include_global_service_events"], True)
        self.assertIs(trail["enable_log_file_validation"], True)
        self.assertIs(trail["enable_logging"], True)
        [selector] = trail["event_selector"]
        [recorded] = selector.pop("data_resource")
        self.assertEqual(selector, {"read_write_type": "All", "include_management_events": True})
        self.assertNotIn("advanced_event_selector", trail)
        # Data events are paid per event: the buckets of what members gave us, and no other.
        self.assertEqual(recorded["type"], "AWS::S3::Object")
        self.assertIn("in local.recorded_buckets : \"arn:aws:s3:::${bucket}/\"", str(recorded["values"]))
        self.assertEqual(aws_stack.stack(ROOT_STACK)["locals"]["recorded_buckets"], [
            f"${{local.contract.{path}}}" for path in (
                "customer_photos.copy_bucket", "member_api.contact_keys.bucket", "member_api.inquiry.bucket", "member_api.papers.bucket")])

    def test_its_bucket_keeps_a_log_file_for_the_contracts_retention_and_never_shares_it(self) -> None:
        self.assertEqual(CONTRACT["trail"]["retention_days"], 365)
        [rule] = body("aws_s3_bucket_lifecycle_configuration.trail", ROOT_STACK)["rule"]
        self.assertEqual(rule["expiration"], [{"days": "${local.trail.retention_days}"}])
        self.assertNotIn("transition", rule, "a log file is a few KB: a transition costs more than it saves")
        self.assertEqual(body("aws_s3_bucket_server_side_encryption_configuration.trail", ROOT_STACK)["rule"][0]
                         ["apply_server_side_encryption_by_default"], [{"sse_algorithm": "AES256"}])
        block = body("aws_s3_bucket_public_access_block.trail", ROOT_STACK)
        self.assertTrue(all(block[key] is True for key in ("block_public_acls", "block_public_policy", "ignore_public_acls", "restrict_public_buckets")))
        self.assertEqual(body("aws_s3_bucket.trail", ROOT_STACK)["lifecycle"], [{"prevent_destroy": True}])

    def test_only_cloudtrail_writes_and_only_for_this_trail(self) -> None:
        policy = statements("data.aws_iam_policy_document.trail_bucket", ROOT_STACK)
        self.assertEqual(set(policy), {"CloudTrailChecksTheAcl", "CloudTrailWritesThisAccountsLogs", "OnlyOverTls"})
        for sid in ("CloudTrailChecksTheAcl", "CloudTrailWritesThisAccountsLogs"):
            statement = policy[sid]
            self.assertEqual(statement["principals"], [{"type": "Service", "identifiers": ["cloudtrail.amazonaws.com"]}], sid)
            self.assertEqual(statement["condition"], [{"test": "StringEquals", "variable": "aws:SourceArn", "values": ["${local.trail_arn}"]}], sid)
        self.assertEqual(policy["CloudTrailWritesThisAccountsLogs"]["resources"], ["${local.trail_bucket}/AWSLogs/${local.account}/*"])
        self.assertEqual(policy["OnlyOverTls"]["effect"], "Deny")

    def test_every_bucket_block_of_the_fixed_layer_is_the_trails(self) -> None:
        # test_aws_ci_identity holds every aws_s3_bucket kind of the layer by NeverTheTrail, which names this bucket only.
        # Beside it, the policy of the members' data keys bucket, which infra/aws makes (member-keys-guard.tf): a policy no
        # CI role may write (a bucket's policy is this layer's to set), on a bucket that is not the layer's; and the other
        # buckets' TLS rule for the same reason (tls-only.tf, test_aws_tls_only). The members' papers' bucket is made there
        # too, so it never stands without that rule or open to the public (keep.tf holds both); its other
        # settings are infra/aws's. And the web's static files' bucket, whose policy lets the front read it (kept-static.tf);
        # and the tables' bucket, whole (tables.tf).
        made = aws_stack.stack(ROOT_STACK)["resource"]
        for kind, blocks in made.items():
            if kind.startswith("aws_s3_bucket"):
                beside = {"aws_s3_bucket_policy": {"member_keys_guard", "tls_only", "kept_static"},
                          "aws_s3_bucket": {"member_papers", "kept_static", "tables"},
                          "aws_s3_bucket_public_access_block": {"member_papers", "kept_static", "tables"},
                          "aws_s3_bucket_versioning": {"tables"},
                          "aws_s3_bucket_lifecycle_configuration": {"kept_static", "tables"}}
                self.assertEqual(set(blocks), {"trail"} | beside.get(kind, set()), kind)
        self.assertEqual(set(made["aws_cloudtrail"]), {"management"})

    def test_no_ci_role_may_stop_change_or_delete_the_trail_or_write_its_bucket(self) -> None:
        backups = statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)["NeverTheBackups"]
        self.assertEqual((backups["effect"], backups["resources"], "condition" in backups), ("Deny", ["*"], False))
        for call in ("DeleteBackupVaultLockConfiguration", "DeleteRecoveryPoint", "UpdateRecoveryPointLifecycle"):
            self.assertIn(f"backup:{call}", backups["actions"])
        guard = statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)["NeverTheTrail"]
        self.assertEqual(guard["effect"], "Deny")
        self.assertEqual(guard["resources"], ["${local.trail_arn}", "${local.trail_bucket}*"])
        for action in ("cloudtrail:Stop*", "cloudtrail:Delete*", "cloudtrail:Update*", "cloudtrail:Put*", "s3:Put*", "s3:Delete*"):
            self.assertIn(action, guard["actions"])
        # And on every workload role, whose policies a CI stack writes (2026-12-15 security review).
        boundary = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)["NeverTheTrail"]
        self.assertEqual({key: boundary[key] for key in ("effect", "actions", "resources")},
                         {key: guard[key] for key in ("effect", "actions", "resources")})
        # The guard is on every CI role (test_every_ci_role_carries_the_guard_and_none_can_take_it_off).
        self.assertEqual(body("aws_iam_policy.ai_node_guard", ROOT_STACK)["policy"], "${data.aws_iam_policy_document.ai_node_guard.json}")


if __name__ == "__main__":
    unittest.main()

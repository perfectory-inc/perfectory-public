"""What cannot be taken back is told (infra/aws keep-alarm.tf), and the two databases carry the tag the fixed layer holds
them by (infra/aws-ci-root keep.tf)."""

from __future__ import annotations

import json
import re
import unittest

import aws_stack
from aws_stack import body, statements

CI_STACK = aws_stack.STACK.parent / "aws-ci"
LAKEKEEPER = aws_stack.STACK.parent / "aws-lakekeeper"


class WhatCannotBeTakenBackIsTold(unittest.TestCase):
    def test_the_rule_names_every_such_call_and_tells_the_alarm_topic(self) -> None:
        pattern = body("aws_cloudwatch_event_rule.keep")["event_pattern"]
        for call in ("ConsoleLogin", "DeleteDBInstance", "DeleteDBInstanceAutomatedBackup", "DeleteDBSnapshot", "ModifyDBInstance", "DeleteSecret",
                     "ScheduleKeyDeletion", "DeleteRecoveryPoint", "DeleteBackupVaultLockConfiguration", "PutBucketLifecycle", "PutBucketVersioning"):
            self.assertIn(f'"{call}"', pattern)
        for asked in ("deletionProtection", "backupRetentionPeriod", "newDBInstanceIdentifier"):
            self.assertIn(asked, pattern)
        # A refused try is told too: no word of the error in the pattern.
        self.assertNotIn("errorCode", pattern)
        target = body("aws_cloudwatch_event_target.keep")
        self.assertEqual((target["arn"], target["role_arn"]), ("${aws_sns_topic.alarms.arn}", "${aws_iam_role.alarm_ok.arn}"))
        [transformer] = target["input_transformer"] if isinstance(target["input_transformer"], list) else [target["input_transformer"]]
        template = transformer["input_template"]
        for name in transformer["input_paths"]:
            self.assertIn(f"<{name}>", template)
            template = template.replace(f"<{name}>", name)
        self.assertEqual(json.loads(template)["source"], "custom")

    def test_only_the_copies_made_to_be_deleted_are_left_out(self) -> None:
        pattern = body("aws_cloudwatch_event_rule.keep")["event_pattern"]
        self.assertEqual(sorted(set(re.findall(r'"([^"]*\*[^"]*)"', pattern))),
                         ["${local.project}-restored-*", "*-pre-apply-*", "awsbackup-restore-test-*", "awsbackup:*"])
        self.assertEqual(body("local.restored_instances"), "${local.rds_arn}:db:${local.project}-restored-*")
        script = (aws_stack.STACK.parents[3] / "scripts/deploy/aws-stack.py").read_text(encoding="utf-8")
        self.assertIn('SNAPSHOT_MARK = "-pre-apply-"', script)

    def test_a_root_sign_in_is_carried_from_the_regions_cloudtrail_records_it_in(self) -> None:
        regions = ["us-east-1", "us-east-2", "us-west-2"]
        for region in regions:
            self.assertIn(f'"{region}"', json.dumps(body("local.root_sign_in_regions")).replace('\\"', '"'))
        rule, target = body("aws_cloudwatch_event_rule.root_sign_in"), body("aws_cloudwatch_event_target.root_sign_in")
        self.assertEqual((rule["for_each"], rule["region"], target["region"]), ("${local.root_sign_in_regions}", "${each.key}", "${each.key}"))
        self.assertEqual(target["arn"], "arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default")
        [allowed] = [statement for sid, statement in statements("data.aws_iam_policy_document.apply_serving", CI_STACK).items() if sid == "RelayTheRootSignIn"] or [None]
        self.assertIsNotNone(allowed, "the apply role may make the rules")
        for region in regions:
            self.assertIn(region, json.dumps(allowed["resources"]))

    def test_both_databases_carry_the_keep_tag_and_so_do_their_snapshots(self) -> None:
        for address, stack, contract in (("aws_db_instance.platform", aws_stack.BASE, "local.contract"), ("aws_db_instance.catalog", LAKEKEEPER, "local.platform")):
            instance = body(address, stack)
            self.assertIn(f"{contract}.ci.root.keep_tag", json.dumps(instance["tags"]), address)
            self.assertIs(instance["copy_tags_to_snapshot"], True, address)


if __name__ == "__main__":
    unittest.main()

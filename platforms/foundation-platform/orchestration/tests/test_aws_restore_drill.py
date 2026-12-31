"""The platform database's first restore drill (W130d P5, coordinator 2026-12-11): infra/aws/restore-drill.sh, run with
SSO, takes AWS Backup's on-demand path with the restore testing selection's pieces (backup.tf), since no call starts a
restore testing plan now. It runs here against a fake `aws` that answers as AWS does and records the calls."""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

import aws_stack

SCRIPT = aws_stack.STACK / "restore-drill.sh"
CONTRACT = json.loads((aws_stack.STACK.parents[1] / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
# A fake `aws`: records each call; answers what the script reads; the restore job ends in $RESTORE_STATE.
FAKE_AWS = """#!/usr/bin/env bash
echo "$*" >> "$CALLS"
case "$1 $2" in
  "sts get-caller-identity") echo "$ACCOUNT" ;;
  "rds describe-db-instances")
    case "$*" in
      *restore-drill*) [ "$RESTORE_STATE" = COMPLETED ] || exit 254; echo "available postgres 17.6 20" ;;
      *) printf 'arn:aws:rds:ap-northeast-2:1:db:perfectory-platform\tplatform-subnets\tsg-1,sg-2\n' ;;
    esac ;;
  "backup start-backup-job") echo backup-1 ;;
  "backup describe-backup-job")
    # As AWS answers: a backup job has State, and asking it for Status prints None.
    case "$*" in *RecoveryPointArn*) echo point-1 ;; *"--query State"*) echo COMPLETED ;; *) echo None ;; esac ;;
  "backup get-recovery-point-restore-metadata") echo '{"DBInstanceIdentifier": "old", "DBSnapshotIdentifier": "awsbackup:job-1", "Port": "0", "InformationalOnly:Encrypted": "true", "DBParameterGroupName": "pg-1", "Engine": "postgres"}' ;;
  "backup start-restore-job") echo restore-1 ;;
  "backup describe-restore-job") echo "$RESTORE_STATE" ;;
  "rds delete-db-instance") echo deleting ;;
esac
"""


class TheFirstRestoreDrill(unittest.TestCase):
    def run_drill(self, restore_state: str) -> tuple[subprocess.CompletedProcess, list[str]]:
        bash = shutil.which("bash")
        if bash is None:
            self.skipTest("no bash here")
        with tempfile.TemporaryDirectory() as directory:
            work = pathlib.Path(directory)
            fake = work / "aws"
            fake.write_text(FAKE_AWS, encoding="utf-8", newline="\n")
            fake.chmod(0o755)
            env = {**os.environ, "PATH": f"{work}{os.pathsep}{os.environ['PATH']}", "CALLS": str(work / "calls"),
                   "ACCOUNT": CONTRACT["account"]["id"], "RESTORE_STATE": restore_state}
            result = subprocess.run([bash, str(SCRIPT)], env=env, capture_output=True, text=True, check=False)
            return result, (work / "calls").read_text(encoding="utf-8").splitlines()

    def test_it_backs_up_into_the_plan_s_vault_restores_with_the_selection_s_pieces_and_deletes_the_copy(self) -> None:
        result, calls = self.run_drill("COMPLETED")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("restore-drill: passed", result.stdout)
        [backup] = [call for call in calls if call.startswith("backup start-backup-job")]
        self.assertIn(f"--backup-vault-name {CONTRACT['backup']['vault']}", backup)
        self.assertIn("role/perfectory-platform-backup", backup)
        self.assertIn(f"DeleteAfterDays={CONTRACT['backup']['daily']['retention_days']}", backup)
        [restore] = [call for call in calls if call.startswith("backup start-restore-job")]
        metadata = json.loads(restore.split("--metadata ", 1)[1].split(" --query", 1)[0])
        # AWS Backup refuses what the metadata call echoes back (DBSnapshotIdentifier, Port "0", InformationalOnly:*).
        self.assertEqual(set(metadata), {"DBParameterGroupName", "DBInstanceIdentifier", "DBInstanceClass", "DBSubnetGroupName",
                                         "VpcSecurityGroupIds", "MultiAZ", "DeletionProtection"})
        self.assertTrue(metadata["DBInstanceIdentifier"].startswith(f"{CONTRACT['database']['identifier']}-restore-drill-"))
        self.assertEqual((metadata["DBInstanceClass"], metadata["DBSubnetGroupName"], json.loads(metadata["VpcSecurityGroupIds"])),
                         (CONTRACT["database"]["instance_class"], "platform-subnets", ["sg-1", "sg-2"]))
        delete = [call for call in calls if call.startswith("rds delete-db-instance")]
        self.assertEqual(len(delete), 1)
        self.assertIn(metadata["DBInstanceIdentifier"], delete[0])
        self.assertIn("--skip-final-snapshot", delete[0])

    def test_a_failed_restore_fails_the_drill(self) -> None:
        result, calls = self.run_drill("FAILED")
        self.assertEqual(result.returncode, 1)
        self.assertIn("restore job restore-1 FAILED", result.stderr)
        self.assertFalse([call for call in calls if call.startswith("rds delete-db-instance")])

    def test_another_account_asks_nothing_of_backup(self) -> None:
        bash = shutil.which("bash")
        if bash is None:
            self.skipTest("no bash here")
        with tempfile.TemporaryDirectory() as directory:
            work = pathlib.Path(directory)
            (work / "aws").write_text(FAKE_AWS, encoding="utf-8", newline="\n")
            (work / "aws").chmod(0o755)
            env = {**os.environ, "PATH": f"{work}{os.pathsep}{os.environ['PATH']}", "CALLS": str(work / "calls"),
                   "ACCOUNT": "000000000000", "RESTORE_STATE": "COMPLETED"}
            result = subprocess.run([bash, str(SCRIPT)], env=env, capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, 1)
            self.assertNotIn("backup", (work / "calls").read_text(encoding="utf-8"))


class BothDatabasesKeepTheirDailyBackupsAlike(unittest.TestCase):
    def test_both_databases_keep_their_daily_backups_by_the_one_contract_value(self) -> None:
        # Owner 2026-12-19: one rule for both. Owner 2026-12-31: a week to any second; the locked daily copies stay 35 days.
        platform = aws_stack.stack()["resource"]["aws_db_instance"]["platform"]
        catalog = aws_stack.stack(aws_stack.STACK.parent / "aws-lakekeeper")["resource"]["aws_db_instance"]["catalog"]
        self.assertEqual(platform["backup_retention_period"], "${local.contract.backup.point_in_time.days}")
        self.assertEqual(catalog["backup_retention_period"], "${local.platform.backup.point_in_time.days}")
        self.assertEqual((CONTRACT["backup"]["point_in_time"]["days"], CONTRACT["backup"]["daily"]["retention_days"]), (7, 35))
        self.assertEqual(platform["backup_window"], "${local.contract.backup.daily.window_utc}")
        self.assertEqual(catalog["backup_window"], "${local.platform.backup.daily.window_utc}")
        self.assertEqual(platform["maintenance_window"], "${local.database.maintenance_window_utc}")
        self.assertEqual(catalog["maintenance_window"], "${local.platform.database.maintenance_window_utc}")

    def test_the_vault_s_snapshots_start_clear_of_both_windows(self) -> None:
        # AWS Backup cannot start an RDS backup from an hour before the instance's backup or maintenance window until it
        # ends (developer guide, Troubleshooting): at 04:00 KST the window would have refused the 03:00 ones.
        self.assertEqual(CONTRACT["backup"]["timezone"], "Asia/Seoul")
        schedules = CONTRACT["backup"]["monthly"]["schedule"], CONTRACT["backup"]["daily"]["copy_schedule"]
        starts = [(int(hour) * 60 + int(minute) - 9 * 60) % 1440
                  for minute, hour in (each.removeprefix("cron(").split()[:2] for each in schedules)]
        for window in (CONTRACT["backup"]["daily"]["window_utc"],
                       CONTRACT["database"]["maintenance_window_utc"].replace("sat:", "")):
            start, end = (int(at[:2]) * 60 + int(at[3:]) for at in window.split("-"))
            self.assertLess(start, end, window)
            for at in starts:
                self.assertFalse(start - 60 <= at < end, window)


class EveryDatabaseIsBackedUpAndDrilledMonthly(unittest.TestCase):
    def test_the_platform_s_and_the_catalog_s_instances_are_in_the_plan_and_the_restore_test(self) -> None:
        # The catalog's database had automated backups alone and had never been restored (2026-12-19).
        resources = aws_stack.stack()["resource"]
        catalog = "${local.catalog_database_arn}"
        backed_up = {arn for selection in resources["aws_backup_selection"].values() for arn in selection["resources"]}
        drilled = {arn for selection in resources["aws_backup_restore_testing_selection"].values()
                   for arn in selection["protected_resource_arns"]}
        for found in (backed_up, drilled):
            self.assertEqual(found, {"${aws_db_instance.platform.arn}", catalog})
        named = aws_stack.stack()["locals"]["catalog_database_arn"]
        self.assertTrue(named.endswith(":db:${local.catalog_database.identifier}"), named)
        restore = resources["aws_backup_restore_testing_selection"]["catalog"]["restore_metadata_overrides"]
        self.assertEqual(restore["dbInstanceClass"], "${local.catalog_database.instance_class}")
        # Each copy lands in a group of its own, which only the content check reaches, on Postgres' port.
        for selection in resources["aws_backup_restore_testing_selection"].values():
            self.assertEqual(selection["restore_metadata_overrides"]["vpcSecurityGroupIds"],
                             "${jsonencode([aws_security_group.restore_drill.id])}")
        rules = {address: value for address, value in aws_stack.blocks()
                 if address.startswith(("aws_vpc_security_group_ingress_rule.", "aws_vpc_security_group_egress_rule."))}
        self.assertEqual(
            sorted(address for address, value in rules.items() if "restore_drill" in json.dumps(value)),
            ["aws_vpc_security_group_egress_rule.restore_sign_in_copy",
             "aws_vpc_security_group_egress_rule.restore_validation_copy",
             "aws_vpc_security_group_ingress_rule.restore_drill_from_sign_in",
             "aws_vpc_security_group_ingress_rule.restore_drill_from_validation"])
        way_in = rules["aws_vpc_security_group_ingress_rule.restore_drill_from_validation"]
        self.assertEqual((way_in["from_port"], way_in["to_port"], way_in["referenced_security_group_id"]),
                         (5432, 5432, "${aws_security_group.restore_validation.id}"))
        self.assertNotIn("ingress", resources["aws_security_group"]["restore_drill"])
        self.assertNotIn("egress", resources["aws_security_group"]["restore_drill"])


class EveryDrillIsCheckedAndEveryFailureHeard(unittest.TestCase):
    def test_a_completed_restore_test_starts_the_check_and_a_failed_restore_is_heard(self) -> None:
        resources = aws_stack.stack()["resource"]
        rule = resources["aws_cloudwatch_event_rule"]["restore_completed"]["event_pattern"]
        # A restore job's event names its state status (AWS Backup's restore testing validation guide).
        for needed in ('"Restore Job State Change"', 'status', '"COMPLETED"', 'restoreTestingPlanArn',
                       'restore-testing-plan:${local.contract.backup.restore_test.plan}-*'):
            self.assertIn(needed, rule)
        target = resources["aws_cloudwatch_event_target"]["restore_completed"]
        self.assertEqual(target["arn"], "${aws_sfn_state_machine.restore_validation.arn}")
        failed = resources["aws_cloudwatch_event_rule"]["backup_failed"]["for_each"]
        self.assertEqual(failed, {"backup": "state", "restore": "status"})
        expected = aws_stack.stack()["locals"]["restore_expected_databases"]
        self.assertEqual(len(expected), 2)


if __name__ == "__main__":
    unittest.main()

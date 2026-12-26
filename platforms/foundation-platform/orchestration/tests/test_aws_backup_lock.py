"""The backup vault's governance lock (contract backup.lock_reason): CI sets it to the contract's numbers alone, and no CI
role lifts it, deletes a backup or shortens its life; compliance mode, which nobody could undo, is never asked for."""

from __future__ import annotations

import fnmatch
import unittest

from aws_stack import BASE, PLATFORM, blocks, body, contract, statements

CI_STACK = PLATFORM / "infra" / "aws-ci"
NEVER = ("DeleteBackupVaultLockConfiguration", "DeleteRecoveryPoint", "DisassociateRecoveryPoint", "UpdateRecoveryPointLifecycle")


class TheVaultsLock(unittest.TestCase):
    def test_the_vault_is_locked_between_the_two_periods_and_not_in_compliance_mode(self) -> None:
        self.assertEqual(body("aws_backup_vault_lock_configuration.platform", BASE), {
            "backup_vault_name": "${aws_backup_vault.platform.name}",
            "min_retention_days": "${local.backup.daily.retention_days}",
            "max_retention_days": "${local.backup.monthly.delete_after_days}"})

    def test_a_locked_copy_is_taken_every_day_and_every_month_each_with_its_own_life(self) -> None:
        self.assertEqual({rule["rule_name"]: (rule["target_vault_name"], rule["schedule"], rule["lifecycle"][0]["delete_after"])
                          for rule in body("aws_backup_plan.platform", BASE)["rule"]}, {
            "daily": ("${aws_backup_vault.platform.name}", "${local.backup.daily.copy_schedule}",
                      "${local.backup.daily.retention_days}"),
            "monthly": ("${aws_backup_vault.platform.name}", "${local.backup.monthly.schedule}",
                        "${local.backup.monthly.delete_after_days}")})

    def test_a_day_without_a_finished_copy_is_told(self) -> None:
        alarm = body("aws_cloudwatch_metric_alarm.backup_late", BASE)
        # AWS Backup sends no number for an hour in which it finished none.
        self.assertEqual((alarm["treat_missing_data"], alarm["comparison_operator"], alarm["threshold"]),
                         ("breaching", "LessThanThreshold", 1))
        self.assertEqual((alarm["period"], alarm["evaluation_periods"]), (3600, "${local.backup.daily.late_after_hours}"))
        self.assertGreater(contract()["backup"]["daily"]["late_after_hours"], 24)

    def test_ci_sets_that_lock_alone_and_never_lifts_it(self) -> None:
        documents = {address: statements(address, CI_STACK) for address, _ in blocks(CI_STACK)
                     if address.startswith("data.aws_iam_policy_document.")}
        locks = [statement for each in documents.values() for statement in each.values()
                 if any("VaultLock" in action for action in statement.get("actions", []))]
        self.assertEqual([(each["actions"], each["resources"]) for each in locks], [
            (["backup:PutBackupVaultLockConfiguration"],
             ["arn:aws:backup:${local.region}:${local.account}:backup-vault:${local.contract.backup.vault}"])])
        self.assertEqual([(each["test"], each["variable"], each["values"]) for each in locks[0]["condition"]], [
            ("NumericEquals", "backup:MinRetentionDays", ["${local.contract.backup.daily.retention_days}"]),
            ("NumericEquals", "backup:MaxRetentionDays", ["${local.contract.backup.monthly.delete_after_days}"]),
            ("Null", "backup:ChangeableForDays", ["true"])])
        for address, each in documents.items():
            for sid, statement in each.items():
                if statement.get("effect", "Allow") == "Allow":
                    granted = [action for action in statement.get("actions", []) for call in NEVER
                               if fnmatch.fnmatchcase(f"backup:{call}", action)]
                    self.assertEqual(granted, [], f"{address} {sid}")


if __name__ == "__main__":
    unittest.main()

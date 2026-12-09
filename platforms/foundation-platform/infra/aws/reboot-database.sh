#!/usr/bin/env bash
# A static parameter of the platform database takes effect only when the instance restarts (root ADR-0630 §5,
# 2026-12-04 note): #1872's class change restarted perfectory-platform while RDS still had its new parameter group
# to apply, which then stayed pending-reboot, so the contract's max_connections was not in effect.
# terraform_data.database_reboot in dagster.tf runs this when the group's values change. It reboots only when RDS
# says the group waits for one, and waits until the instance is available again. A step the restart cuts, a
# collector's or a load's, runs again in its run after the lanes' one step retry's wait (contract collect.step_retry).
#
# Environment (from dagster.tf): REGION, DB_INSTANCE. AWS_PROFILE is the applier's.
set -euo pipefail

applied() {
  aws rds describe-db-instances --region "$REGION" --db-instance-identifier "$DB_INSTANCE" \
    --query 'DBInstances[0].DBParameterGroups[0].ParameterApplyStatus' --output text
}

aws rds wait db-instance-available --region "$REGION" --db-instance-identifier "$DB_INSTANCE"
status="$(applied)"
# RDS shows "applying" while it takes the group in, before it says whether a reboot is owed.
for ((attempt = 0; attempt < 60; attempt++)); do
  [ "$status" = applying ] || break
  sleep 10
  status="$(applied)"
done
if [ "$status" != pending-reboot ]; then
  echo "reboot-database: $DB_INSTANCE parameters $status; no reboot"
  exit 0
fi
echo "reboot-database: $DB_INSTANCE parameters pending-reboot; rebooting"
aws rds reboot-db-instance --region "$REGION" --db-instance-identifier "$DB_INSTANCE" \
  --query 'DBInstance.DBInstanceStatus' --output text
aws rds wait db-instance-available --region "$REGION" --db-instance-identifier "$DB_INSTANCE"
status="$(applied)"
echo "reboot-database: $DB_INSTANCE parameters $status"

#!/usr/bin/env bash
# The platform database's first restore drill, now (W130d P5, coordinator 2026-12-11): the host's backups and drills
# retire once one restore on AWS has passed, and the monthly restore testing (backup.tf) first runs on 2027-01-02,
# after the first monthly snapshot of 2027-01-01. AWS Backup has no call that starts a restore testing plan now, so this
# takes the documented on-demand path with the same pieces: an on-demand backup of the instance into the plan's vault
# with the plan's role, kept as the daily backups are (database.backup_retention_days), then a restore of that recovery
# point with the restore testing selection's overrides (the instance's class, subnet group and security groups), and
# the restored instance deleted once it is available. Every failed job also tells the alarm topic (backup.tf).
#
#     AWS_PROFILE=<SSO> restore-drill.sh     prints job ids, states and the restored instance; exit 0 only on a pass
#
# Cost (2026-12-11): 1 hour of the instance class at most, and the on-demand snapshot's storage for its 35 days.
set -euo pipefail

contract="$(dirname "${BASH_SOURCE[0]}")/../../config/aws-platform.contract.json"
spec_text="$(python3 -I -c 'import json, sys
c = json.load(open(sys.argv[1], encoding="utf-8"))
print(c["region"]); print(c["database"]["identifier"]); print(c["database"]["instance_class"])
print(c["backup"]["vault"]); print(c["database"]["backup_retention_days"]); print(c["account"]["id"])' "$contract")"
# A python3 on Windows (an operator's Git Bash) ends its lines with CR.
mapfile -t spec <<<"${spec_text//$'\r'/}"
region="${spec[0]}" instance="${spec[1]}" class="${spec[2]}" vault="${spec[3]}" keep_days="${spec[4]}" account="${spec[5]}"
caller="$(aws sts get-caller-identity --query Account --output text)"
[ "$caller" = "$account" ] || { echo "restore-drill: not the platform account $account" >&2; exit 1; }
role="arn:aws:iam::${account}:role/perfectory-platform-backup"
drill="${instance}-restore-drill-$(date -u +%Y%m%d%H%M)"
# shellcheck disable=SC2016 # the backticks are a JMESPath literal for the AWS CLI, not a command substitution
live="$(aws rds describe-db-instances --region "$region" --db-instance-identifier "$instance" \
  --query 'DBInstances[0].[DBInstanceArn, DBSubnetGroup.DBSubnetGroupName, join(`,`, VpcSecurityGroups[].VpcSecurityGroupId)]' \
  --output text)"
read -r arn subnets groups <<<"$live"

# Waits for a job of KIND (backup or restore) to end; prints its state, fails on anything but COMPLETED.
wait_job() {
  # A backup job reports its state as State, a restore job as Status (AWS Backup API); a Windows AWS CLI ends the
  # line with CR.
  local kind="$1" id="$2" state field=Status
  [ "$kind" = backup ] && field=State
  while :; do
    state="$(aws backup "describe-${kind}-job" --region "$region" "--${kind}-job-id" "$id" --query "$field" --output text | tr -d '\r')"
    case "$state" in
      COMPLETED) echo "restore-drill: ${kind} job $id COMPLETED"; return 0 ;;
      FAILED | ABORTED | EXPIRED | CANCELLED) echo "restore-drill: ${kind} job $id $state" >&2; return 1 ;;
    esac
    sleep 30
  done
}

backup="$(aws backup start-backup-job --region "$region" --backup-vault-name "$vault" --resource-arn "$arn" \
  --iam-role-arn "$role" --lifecycle "DeleteAfterDays=${keep_days}" --query BackupJobId --output text)"
echo "restore-drill: backup job $backup of $instance into $vault"
wait_job backup "$backup"
point="$(aws backup describe-backup-job --region "$region" --backup-job-id "$backup" --query RecoveryPointArn --output text)"

metadata="$(aws backup get-recovery-point-restore-metadata --region "$region" --backup-vault-name "$vault" \
  --recovery-point-arn "$point" --query RestoreMetadata --output json \
  | python3 -I -c 'import json, sys
# The metadata call echoes the backup time configuration, some of which the restore refuses (DBSnapshotIdentifier,
# Port "0", InformationalOnly:*). The recovery point already carries the snapshot, so only the parameter group is
# kept from it and the rest are the restore testing selection overrides.
m = {k: v for k, v in json.load(sys.stdin).items() if k == "DBParameterGroupName"}
m.update(DBInstanceIdentifier=sys.argv[1], DBInstanceClass=sys.argv[2], DBSubnetGroupName=sys.argv[3],
         VpcSecurityGroupIds=json.dumps(sys.argv[4].split(",")), MultiAZ="false", DeletionProtection="false")
print(json.dumps(m))' "$drill" "$class" "$subnets" "$groups")"
restore="$(aws backup start-restore-job --region "$region" --recovery-point-arn "$point" --iam-role-arn "$role" \
  --resource-type RDS --metadata "$metadata" --query RestoreJobId --output text)"
echo "restore-drill: restore job $restore as $drill"
status=0
wait_job restore "$restore" || status=1
if aws rds describe-db-instances --region "$region" --db-instance-identifier "$drill" >/dev/null 2>&1; then
  if [ "$status" = 0 ]; then
    aws rds wait db-instance-available --region "$region" --db-instance-identifier "$drill" || status=1
    aws rds describe-db-instances --region "$region" --db-instance-identifier "$drill" \
      --query 'DBInstances[0].[DBInstanceStatus, Engine, EngineVersion, AllocatedStorage]' --output text
  fi
  aws rds delete-db-instance --region "$region" --db-instance-identifier "$drill" --skip-final-snapshot \
    --delete-automated-backups --query DBInstance.DBInstanceStatus --output text
  aws rds wait db-instance-deleted --region "$region" --db-instance-identifier "$drill"
  echo "restore-drill: $drill deleted"
fi
[ "$status" = 0 ] || { echo "restore-drill: FAILED" >&2; exit 1; }
echo "restore-drill: passed (recovery point $point restored as $drill, available, deleted)"

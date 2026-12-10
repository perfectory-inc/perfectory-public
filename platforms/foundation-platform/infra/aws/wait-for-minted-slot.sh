#!/usr/bin/env bash
# The console cutover's order (W130c, coordinator 2026-12-10): the staff task names its map-edit writer token (contract
# staff.map_edit_write_slot) as a secret, and ECS cannot start a task whose secret has no value. The token is minted by
# the Workers deploy (cloudflare-apply, collect.minted_source_secrets), which starts from the same release build as this
# apply. terraform_data.staff_token_minted in staff.tf runs this before the staff task definition changes: it waits
# until the slot has a current version, so the task that joins the console tunnel never starts before its token exists,
# whichever workflow runs first. It reads the slot's version stages only (DescribeSecret), never a value.
#
# Environment (from staff.tf): REGION, SECRET (the slot's ARN), WAIT_SECONDS. AWS_PROFILE is the applier's.
set -euo pipefail

deadline=$((SECONDS + WAIT_SECONDS))
while :; do
  stages="$(aws secretsmanager describe-secret --region "$REGION" --secret-id "$SECRET" \
    --query 'VersionIdsToStages' --output json)"
  if grep -q '"AWSCURRENT"' <<<"$stages"; then
    echo "wait-for-minted-slot: $SECRET has a current version; the staff task may name it"
    exit 0
  fi
  if ((SECONDS >= deadline)); then
    echo "wait-for-minted-slot: $SECRET has no current version after ${WAIT_SECONDS}s: the Workers deploy (cloudflare-apply workers) has not minted it; the staff task is left as it was" >&2
    exit 1
  fi
  sleep 20
done

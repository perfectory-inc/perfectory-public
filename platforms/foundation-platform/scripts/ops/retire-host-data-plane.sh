#!/usr/bin/env bash
# one-off: until the deploy's `retire-host-data-plane` lines say `off`, `removed` or `gone` for everything below (a
# line that says `waiting` is not recorded, so the next deploy asks again); the deletion PR after that deploy removes
# this file, its deploy step and its test.
#
# Shuts the data host down (owner 2026-12-16; coordinator msg_2b9ebea3ed09, msg_c8d642013339; W136). Every host job
# and Compose service that is not the AI node's either has its replacement on AWS or has nothing left to do. The four
# host jobs still enabled (outbox_publish, asset_reconcile, bronze_epoch, bronze_ledger_export) are started only by
# Airflow, which goes here; the deletion PRs remove them from the list. The old server is frozen: this is the last
# deploy it takes.
# Nothing is deleted: every Docker volume stays (the databases' files, Airflow's, Prometheus'), and so does Bronze.
#
#   1. The final dump of the host's foundation database: pg_dump --format=custom of the whole database, streamed
#      to the lakehouse bucket (no local copy: the database is about 112 GB and the root disk had 16 GB free on
#      2026-12-16) at control/evidence/host_final/<date>-foundation.dump, then its sha256 and byte count beside it
#      (<date>-foundation.sha256.json), create-only. It runs as its own unit, `foundation-host-final-dump`, as the
#      ledger exports ran (the jobs' account, the lakehouse writer key's environment file): an upload of hours
#      does not hold the deploy. Until its sha256 document is there, this says `waiting` and turns nothing off.
#   2. The timers and units: the autodeploy (so no deploy follows this one), the Postgres and identity backups,
#      their freshness checks and restore drills (AWS Backup and RDS keep the platform database, config/
#      aws-platform.contract.json backup), the readiness report, and the edge settings apply (cloudflare-apply's,
#      root ADR-0637; the host's has failed since its account token stopped verifying).
#   3. The containers of the Compose projects airflow (Airflow and the host's Dagster), foundation-platform-runtime
#      (Postgres and the monitoring: Prometheus, Alertmanager, node-exporter, cAdvisor), identity-platform-runtime and
#      zitadel-platform (id.perfectory.io is answered by the AWS identity service, whose database is the platform
#      RDS: infra/aws/identity.tf), by their Compose labels, `docker rm -f`.
#
# The AI node's units (litellm, open-webui, the model runtime) are not among them and stay, with host-retention and
# unit-limits. It runs as the deploy's last step (foundation-deploy.sh step 11, `foundation-release.sh
# retire-data-plane`), after that deploy's own Airflow and monitoring steps, so nothing it removes comes back; and it
# turns the autodeploy off, so no later deploy brings any of it back either. The AI node keeps running what it runs.
#
#     retire-host-data-plane.sh          the deploy's one-off: one line per item; exit 0 unless docker or systemd fail
#     retire-host-data-plane.sh dump     the dump unit's body (also: `dump --check` prints done or absent)
set -Eeuo pipefail

prefix=control/evidence/host_final/
database=foundation
dump_unit=foundation-host-final-dump
env_file="${RETIRE_DATA_PLANE_ENV_FILE:-/etc/foundation-platform/source-sweep.env}"
timers=(foundation-autodeploy.timer foundation-postgres-backup.timer foundation-postgres-backup-freshness.timer
  foundation-postgres-restore-drill.timer foundation-identity-backup.timer foundation-identity-backup-freshness.timer
  foundation-identity-restore-drill.timer foundation-readiness-report.timer)
services=(foundation-edge-settings.service foundation-postgres-restore-drill.service
  foundation-identity-restore-drill.service)
# foundation-platform-compute (Trino, Spark one-shots) and datahub stopped weeks ago; their containers go too.
projects=(airflow foundation-platform-runtime identity-platform-runtime zitadel-platform foundation-platform-compute datahub)
# The pinned reference tools/technology-versions.contract.json lists, as ledger-dump-export.sh pins it.
AWS_IMAGE="public.ecr.aws/aws-cli/aws-cli:2.34.39@sha256:9718d8901c16f636fe9d135c52fd5e88d7788f25afee1f95049b15a8e458b474"

# `aws --endpoint-url <lakehouse> <args>` in the pinned CLI, stdin passed through as a stream; with `-` first, stdin
# is copied to /tmp/body inside the container first (put-object reads a file it can seek, ledger-dump-export.sh).
lakehouse() {
  local endpoint uid gid body=false
  if [[ "$1" == "-" ]]; then
    body=true
    shift
  fi
  uid="$(id -u)"
  gid="$(id -g)"
  if [[ -n "${FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT:-}" ]]; then
    endpoint="${FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT}"
  else
    endpoint="https://${FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID:?set the lakehouse endpoint or account id}.r2.cloudflarestorage.com"
  fi
  AWS_ACCESS_KEY_ID="${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID:?}" \
    AWS_SECRET_ACCESS_KEY="${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY:?}" \
    docker run --rm -i --memory 512m --user "${uid}:${gid}" -e HOME=/tmp -e AWS_ACCESS_KEY_ID \
    -e AWS_SECRET_ACCESS_KEY -e AWS_DEFAULT_REGION=auto --entrypoint /bin/sh "${AWS_IMAGE}" -c \
    'if [ "$1" = true ]; then cat > /tmp/body; fi; shift; exec aws "$@"' sh "${body}" --endpoint-url "${endpoint}" "$@"
}

dumped() {
  local bucket="${FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET:?}" listing
  listing="$(lakehouse s3api list-objects-v2 --bucket "${bucket}" --prefix "${prefix}" --query 'Contents[].Key' \
    --output text </dev/null)"
  tr '\t' '\n' <<<"${listing}" | grep -E -- "-${database}[.]sha256[.]json\$" | tail -1 || true
}

dump() {
  local bucket="${FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET:?}" done_key container name sums size sha dumped_at hash_pid count_pid
  done_key="$(dumped)"
  if [[ "${1:-}" == --check ]]; then
    [[ -n "${done_key}" ]] && echo "done ${done_key}" || echo absent
    return 0
  fi
  if [[ -n "${done_key}" ]]; then echo "${dump_unit}: already dumped (${done_key})"; return 0; fi
  container="$(docker ps -q --filter label=com.docker.compose.project=foundation-platform-runtime \
    --filter label=com.docker.compose.service=postgres)"
  [[ -n "${container}" && "${container}" != *$'\n'* ]] || { echo "${dump_unit}: expected one running postgres" >&2; return 1; }
  name="$(date -u +%F)-${database}"
  sums="$(mktemp -d)"
  # One pass: the archive goes to the bucket as it is written, its sha256 and length taken on the way by two readers
  # of named pipes, each waited for by its own exit status. The CLI's stream upload is multipart; --expected-size
  # sizes its parts for a dump past 50 GB.
  mkfifo "${sums}/to-hash" "${sums}/to-count"
  sha256sum <"${sums}/to-hash" >"${sums}/sha256" &
  hash_pid=$!
  wc -c <"${sums}/to-count" >"${sums}/bytes" &
  count_pid=$!
  # shellcheck disable=SC2016 # expanded by the container's shell, from the container's own env
  docker exec "${container}" sh -c 'pg_dump -U "$POSTGRES_USER" -d "$1" --format=custom' sh "${database}" \
    | tee "${sums}/to-hash" "${sums}/to-count" \
    | lakehouse s3 cp - "s3://${bucket}/${prefix}${name}.dump" --expected-size 200000000000 --only-show-errors
  wait "${hash_pid}"
  wait "${count_pid}"
  read -r sha _ <"${sums}/sha256"
  read -r size <"${sums}/bytes"
  [[ "${size}" =~ ^[0-9]+$ && "${size}" -gt 5 ]] || { echo "${dump_unit}: pg_dump wrote nothing" >&2; return 1; }
  dumped_at="$(date -u +%FT%TZ)"
  printf '{"schema":"foundation-platform.host-final-dump.v1","database":"%s","key":"%s%s.dump","sha256":"%s","bytes":%s,"dumped_at":"%s"}' \
    "${database}" "${prefix}" "${name}" "${sha}" "${size}" "${dumped_at}" >"${sums}/doc"
  # The document last and create-only: it marks a whole dump, and the deploy's one-off waits for it.
  lakehouse - s3api put-object --bucket "${bucket}" --key "${prefix}${name}.sha256.json" --content-type application/json \
    --if-none-match '*' --body /tmp/body --output text --query ETag <"${sums}/doc" >/dev/null
  echo "${dump_unit}: wrote ${prefix}${name}.dump (sha256 ${sha}, ${size} bytes)"
  rm -rf "${sums}"
}

# as_dump_account <systemd-run option>... -- <this script's argument>...
as_dump_account() {
  local self options=()
  self="$(readlink -f "${BASH_SOURCE[0]}")"
  while [[ "$1" != -- ]]; do
    options+=("$1")
    shift
  done
  shift
  systemd-run --quiet --collect --uid=foundation-platform --gid=foundation-platform -p EnvironmentFile="${env_file}" \
    -p PrivateTmp=yes -p NoNewPrivileges=yes "${options[@]}" bash "${self}" "$@"
}

if [[ "${1:-}" == dump ]]; then
  shift
  dump "$@"
  exit
fi

# 1. The final dump, before anything stops.
# Whether the dump runs is job_units.py's answer (root ADR-0184), as every host script asks it; no answer is "waiting".
here="$(readlink -f "${BASH_SOURCE[0]}")"
job_units="${here%/*}/../deploy/job_units.py"
dump_running="$(python3 -I -B "${job_units}" running "${dump_unit}.service")" || dump_running=unknown
if [[ -n "${dump_running}" ]]; then
  echo "retire-host-data-plane dump: waiting (${dump_unit} is running)"
  exit 0
fi
state="$(as_dump_account --wait --pipe -- dump --check)" || { echo "retire-host-data-plane dump: waiting (the bucket could not be read)"; exit 0; }
if [[ "${state}" != done* ]]; then
  as_dump_account --unit="${dump_unit}" -p RuntimeMaxSec=12h -- dump
  echo "retire-host-data-plane dump: waiting (${dump_unit} started)"
  exit 0
fi
echo "retire-host-data-plane dump: ${state#done }"

status=0
# 2. Timers, then units.
for unit in "${timers[@]}" "${services[@]}"; do
  load="$(systemctl show -p LoadState --value "${unit}")" || load=unknown
  if [[ "${load}" != loaded ]]; then
    echo "retire-host-data-plane ${unit}: gone"
  elif systemctl disable --now "${unit}" >/dev/null 2>&1; then
    systemctl reset-failed "${unit}" >/dev/null 2>&1 || true
    echo "retire-host-data-plane ${unit}: off"
  else
    echo "retire-host-data-plane ${unit}: could not be turned off" >&2
    status=1
  fi
done
# 3. Containers, by project; their volumes stay.
for project in "${projects[@]}"; do
  if ! ids="$(docker ps -aq --filter "label=com.docker.compose.project=${project}")"; then
    echo "retire-host-data-plane ${project}: docker could not list its containers" >&2
    status=1
    continue
  fi
  if [[ -z "${ids}" ]]; then
    echo "retire-host-data-plane ${project}: gone"
    continue
  fi
  # shellcheck disable=SC2086 # one container id per word
  if docker rm -f ${ids} >/dev/null; then
    echo "retire-host-data-plane ${project}: removed"
  else
    echo "retire-host-data-plane ${project}: removal failed" >&2
    status=1
  fi
done
exit "${status}"

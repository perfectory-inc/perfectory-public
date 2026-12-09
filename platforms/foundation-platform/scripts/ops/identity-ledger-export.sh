#!/usr/bin/env bash
# The identity ledger's move to AWS, its host half (owner D2 2026-12-08: a fresh Zitadel on AWS, the identity ledger
# moved by dump and restore with its rows counted before and after; root ADR-0644 2026-12-09 addendum, W130).
#
# Once, it writes the identity database's ledger to the lakehouse bucket, create-only, beside the table groups' exports:
#   control/evidence/ledger_move/<date>-identity-ledger.dump         pg_dump --data-only --format=custom of TABLES
#   control/evidence/ledger_move/<date>-identity-ledger.counts.json  each table's rows
# The AWS rollout restores the export infra/aws/identity-ledger.tf names (orchestration/dagster/aws/identity_ledger.py
# fetches it, infra/aws/identity-ledger-restore.sql restores, re-links the owner and compares its counts with these).
# Each table is counted before and after the dump: a write in between makes them differ, nothing is written and the
# run fails (the next one tries again). The staff sessions and revoked token ids stay behind: they belong to the old
# Zitadel's tokens. Once an export's counts are there it writes nothing.
#
# The host job bronze_ledger_export runs it (bronze-ledger-export.sh), with the lakehouse writer key. The database is
# the identity runtime's identity-db container, reached as the backup reaches it (identity-backup-lib.sh): docker exec,
# with the container's own superuser and database. The unit's /tmp is its own, which the Docker daemon does not see, so
# every object goes to the CLI on its stdin.
set -Eeuo pipefail

prefix="control/evidence/ledger_move/"
name="$(date -u +%F)-identity-ledger"
tables=(staff staff_role service_principal service_capability_grant_record outbox_event)
# The pinned reference tools/technology-versions.contract.json lists: the first CLI here with put-object --if-none-match.
LEDGER_AWS_IMAGE="public.ecr.aws/aws-cli/aws-cli:2.34.39@sha256:9718d8901c16f636fe9d135c52fd5e88d7788f25afee1f95049b15a8e458b474"
# The bucket's address as the publisher takes it (lakehouse_settings.rs): the endpoint, or the account id.
if [[ -n "${FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT:-}" ]]; then
    endpoint="${FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT}"
else
    endpoint="https://${FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID:?set FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT or _ACCOUNT_ID}.r2.cloudflarestorage.com"
fi
bucket="${FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET:?set FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET}"
: "${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID:?set FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID}"
: "${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY:?set FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY}"
uid="$(id -u)"
gid="$(id -g)"

# `aws --endpoint-url <lakehouse> <args>`; with `-` as the first argument, stdin goes to the container first and is
# the body (the one argument `/tmp/body`). --memory 512m: the CLI's measured peak was 133 MiB (identity-backup-lib.sh).
# These comments stay above the command: a comment line between its lines would end it there (2026-11-13).
lakehouse() {
    local body=false
    if [[ "$1" == "-" ]]; then
        body=true
        shift
    fi
    AWS_ACCESS_KEY_ID="${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID}" \
        AWS_SECRET_ACCESS_KEY="${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY}" \
        docker run --rm -i --memory 512m --user "${uid}:${gid}" -e HOME=/tmp -e AWS_ACCESS_KEY_ID \
        -e AWS_SECRET_ACCESS_KEY -e AWS_DEFAULT_REGION=auto --entrypoint /bin/sh "${LEDGER_AWS_IMAGE}" -c \
        'if [ "$1" = true ]; then cat > /tmp/body; else exec </dev/null; fi; shift; exec aws "$@"' \
        sh "${body}" --endpoint-url "${endpoint}" "$@"
}

listing="$(lakehouse s3api list-objects-v2 --bucket "${bucket}" --prefix "${prefix}" --query 'Contents[].Key' --output text)"
exported="$(tr '\t' '\n' <<<"${listing}" | grep -E -- '-identity-ledger\.counts\.json$' || true)"
if [[ -n "${exported}" ]]; then
    printf 'identity-ledger-export: already exported (%s)\n' "${exported//$'\n'/ }"
    exit 0
fi

running="$(docker ps -q --filter "label=com.docker.compose.project=identity-platform-runtime" \
    --filter "label=com.docker.compose.service=identity-db")"
mapfile -t found <<<"${running}"
[[ -n "${running}" ]] || found=()
[[ "${#found[@]}" -eq 1 ]] || { printf 'identity-ledger-export: expected one running identity-db, found %s\n' "${#found[@]}" >&2; exit 1; }
container="${found[0]}"

pairs=()
dump_tables=()
for table in "${tables[@]}"; do
    pairs+=("'${table}', (SELECT count(*) FROM identity.${table})")
    dump_tables+=(--table "identity.${table}")
done
counts_sql="SELECT json_build_object($(IFS=,; printf '%s' "${pairs[*]}"))"
# shellcheck disable=SC2016 # expanded by the container's shell, from the container's own env
count() { docker exec -i "${container}" sh -c 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -XAtq -v ON_ERROR_STOP=1' <<<"${counts_sql}"; }

before="$(count)"
dump="$(mktemp)"
trap 'rm -f "${dump}"' EXIT
# shellcheck disable=SC2016 # expanded by the container's shell, from the container's own env
docker exec "${container}" sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --data-only --format=custom "$@"' \
    sh "${dump_tables[@]}" >"${dump}"
after="$(count)"
if [[ "${before}" != "${after}" ]]; then
    printf 'identity-ledger-export: the ledger changed during the dump (%s, then %s); nothing written\n' "${before}" "${after}" >&2
    exit 1
fi
magic="$(head -c 5 "${dump}")"
[[ "${magic}" == "PGDMP" ]] || { echo "identity-ledger-export: pg_dump wrote no archive" >&2; exit 1; }

dumped_at="$(date -u +%FT%TZ)"
bytes="$(stat -c %s "${dump}")"
counts="$(printf '{"schema":"foundation-platform.identity-ledger-export.v1","name":"%s","dumped_at":"%s","tables":%s}' \
    "${name}" "${dumped_at}" "${after}")"
# The dump first, the counts last: the counts mark a whole export, and the AWS half reads them first.
lakehouse - s3api put-object --bucket "${bucket}" --key "${prefix}${name}.dump" --content-type application/octet-stream \
    --if-none-match '*' --body /tmp/body --output text --query ETag <"${dump}" >/dev/null
lakehouse - s3api put-object --bucket "${bucket}" --key "${prefix}${name}.counts.json" --content-type application/json \
    --if-none-match '*' --body /tmp/body --output text --query ETag <<<"${counts}" >/dev/null
printf 'identity-ledger-export: wrote %s%s.dump (%s bytes) and its counts %s\n' "${prefix}" "${name}" "${bytes}" "${after}"

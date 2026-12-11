#!/usr/bin/env bash
# A ledger's move to AWS by dump and restore, its host half (config/ledger-dumps.contract.json; W130): the identity
# ledger (owner D2 2026-12-08, root ADR-0644 2026-12-09 addendum) and the audit chain (W130 P3 with W136, root ADR-0584).
#
#   ledger-dump-export.sh <ledger>
#
# Once, it writes the ledger's tables to the lakehouse bucket, create-only, beside the table groups' exports:
#   <prefix><date>-<ledger>.dump         pg_dump --data-only --format=custom of the contract's tables
#   <prefix><date>-<ledger>.counts.json  each table's rows, and the contract's facts (one SQL value each)
# The AWS rollout restores the export a stack names by name and sha256 (orchestration/dagster/aws/ledger_dump.py fetches
# it, infra/aws/<ledger>-restore.sql restores and compares its counts and facts with these). Counts and facts are taken
# before and after the dump: a write in between makes them differ, nothing is written and the run fails (the next one
# tries again). A ledger whose `export` is false is not dumped; once an export's counts are there it writes nothing.
#
# The host job bronze_ledger_export runs it (bronze-ledger-export.sh), with the lakehouse writer key. The database is
# the ledger's compose service's container, reached as the backups reach it: docker exec, with the container's own
# superuser and the contract's database (else the container's). The unit's /tmp is its own, which the Docker daemon
# does not see, so every object goes to the CLI on its stdin.
set -Eeuo pipefail

ledger="${1:?usage: ledger-dump-export.sh <ledger>}"
contract="$(dirname "${BASH_SOURCE[0]}")/../../config/ledger-dumps.contract.json"
# One line per field: prefix, export, compose project, compose service, database (or empty), schema, tables, the
# counts and facts SQL.
spec_text="$(python3 - "${contract}" "${ledger}" <<'PY'
import json, re, sys
document = json.load(open(sys.argv[1], encoding="utf-8"))
dump = document["dumps"].get(sys.argv[2])
if dump is None:
    sys.exit(f"ledger-dump-export: {sys.argv[2]!r} is not a ledger of {sys.argv[1]}")
names = [dump["schema"], *dump["tables"], *dump["facts"]]
if not all(re.fullmatch(r"[a-z_][a-z0-9_]*", name) for name in names):
    sys.exit(f"ledger-dump-export: {sys.argv[2]}: a schema, table or fact name is not a plain identifier")
pairs = [f"'{table}', (SELECT count(*) FROM {dump['schema']}.{table})" for table in dump["tables"]]
facts = [f"'{name}', ({sql})" for name, sql in dump["facts"].items()]
database = dump["database"]
print(document["prefix"])
print("true" if dump["export"] else "false")
print(database["compose_project"])
print(database["compose_service"])
print(database["name"] or "")
print(dump["schema"])
print(" ".join(dump["tables"]))
print(f"SELECT json_build_object('tables', json_build_object({', '.join(pairs)}), 'facts', json_build_object({', '.join(facts)}))")
PY
)"
mapfile -t spec <<<"${spec_text}"
[[ "${#spec[@]}" -eq 8 ]] || { echo "ledger-dump-export: could not read ${ledger} from ${contract}" >&2; exit 1; }
prefix="${spec[0]}"
project="${spec[2]}"
service="${spec[3]}"
database="${spec[4]}"
schema="${spec[5]}"
read -r -a tables <<<"${spec[6]}"
counts_sql="${spec[7]}"
if [[ "${spec[1]}" != "true" ]]; then
    printf 'ledger-dump-export: %s is not in its window (export false); nothing dumped\n' "${ledger}"
    exit 0
fi
name="$(date -u +%F)-${ledger}"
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
# the body (the one argument `/tmp/body`). --memory 512m: the CLI's measured peak was 133 MiB (the host's identity backup, measured before it retired in W130e).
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
exported="$(tr '\t' '\n' <<<"${listing}" | grep -E -- "-${ledger}[.]counts[.]json\$" || true)"
if [[ -n "${exported}" ]]; then
    printf 'ledger-dump-export: %s already exported (%s)\n' "${ledger}" "${exported//$'\n'/ }"
    exit 0
fi

running="$(docker ps -q --filter "label=com.docker.compose.project=${project}" \
    --filter "label=com.docker.compose.service=${service}")"
mapfile -t found <<<"${running}"
[[ -n "${running}" ]] || found=()
[[ "${#found[@]}" -eq 1 ]] || { printf 'ledger-dump-export: expected one running %s/%s, found %s\n' "${project}" "${service}" "${#found[@]}" >&2; exit 1; }
container="${found[0]}"

dump_tables=()
for table in "${tables[@]}"; do
    dump_tables+=(--table "${schema}.${table}")
done
# shellcheck disable=SC2016 # expanded by the container's shell, from the container's own env
count() { docker exec -i -e LEDGER_DATABASE="${database}" "${container}" sh -c 'psql -U "$POSTGRES_USER" -d "${LEDGER_DATABASE:-$POSTGRES_DB}" -XAtq -v ON_ERROR_STOP=1' <<<"${counts_sql}"; }

before="$(count)"
dump="$(mktemp)"
trap 'rm -f "${dump}"' EXIT
# shellcheck disable=SC2016 # expanded by the container's shell, from the container's own env
docker exec -e LEDGER_DATABASE="${database}" "${container}" sh -c 'pg_dump -U "$POSTGRES_USER" -d "${LEDGER_DATABASE:-$POSTGRES_DB}" --data-only --format=custom "$@"' \
    sh "${dump_tables[@]}" >"${dump}"
after="$(count)"
if [[ "${before}" != "${after}" ]]; then
    printf 'ledger-dump-export: %s changed during the dump (%s, then %s); nothing written\n' "${ledger}" "${before}" "${after}" >&2
    exit 1
fi
magic="$(head -c 5 "${dump}")"
[[ "${magic}" == "PGDMP" ]] || { echo "ledger-dump-export: pg_dump wrote no archive" >&2; exit 1; }

dumped_at="$(date -u +%FT%TZ)"
bytes="$(stat -c %s "${dump}")"
# `after` is {"tables": {...}, "facts": {...}}; the counts document adds the export's ledger, name and time.
counts="$(printf '{"schema":"foundation-platform.ledger-dump-export.v1","ledger":"%s","name":"%s","dumped_at":"%s","counted":%s}' \
    "${ledger}" "${name}" "${dumped_at}" "${after}")"
# The dump first, the counts last: the counts mark a whole export, and the AWS half reads them first.
lakehouse - s3api put-object --bucket "${bucket}" --key "${prefix}${name}.dump" --content-type application/octet-stream \
    --if-none-match '*' --body /tmp/body --output text --query ETag <"${dump}" >/dev/null
lakehouse - s3api put-object --bucket "${bucket}" --key "${prefix}${name}.counts.json" --content-type application/json \
    --if-none-match '*' --body /tmp/body --output text --query ETag <<<"${counts}" >/dev/null
printf 'ledger-dump-export: wrote %s%s.dump (%s bytes) and its counts %s\n' "${prefix}" "${name}" "${bytes}" "${after}"

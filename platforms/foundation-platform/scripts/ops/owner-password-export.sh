#!/usr/bin/env bash
# The owner's password moves to the AWS Zitadel once (config/owner-password-move.contract.json; W130c, root ADR-0644
# 2026-12-10 addendum 2), its host half.
#
# The staff ledger's one person (identity.staff, whose subject is a user of the host's Zitadel) signs in with a password
# whose bcrypt hash the host's Zitadel keeps in its event store (the newest event of that user with an encodedHash). This
# script pipes that hash from psql straight into openssl, which encrypts it to the contract's public key (RSAES-OAEP,
# SHA-256 and MGF1 SHA-256, KMS's RSAES_OAEP_SHA_256), and writes only the ciphertext, create-only, to the lakehouse
# bucket: <prefix><date>-owner-password.bin. The hash is never on a disk, a command line or in a log. The AWS one-off
# (infra/aws/owner-password.tf, orchestration/dagster/aws/owner_password.py) decrypts it with KMS, sets it and deletes the
# ciphertext. Once one export is there it writes nothing; while the contract's public_key is null it does nothing.
#
# The host job bronze_ledger_export runs it (bronze-ledger-export.sh), with the lakehouse writer key, as it runs the
# ledger dumps (ledger-dump-export.sh, whose CLI and image it shares).
set -Eeuo pipefail

contract="$(dirname "${BASH_SOURCE[0]}")/../../config/owner-password-move.contract.json"
public_key="$(mktemp)"
trap 'rm -f "${public_key}" "${sealed:-}"' EXIT
# Lines: prefix, staff compose project and service, Zitadel's compose project, service and database; the public key, if
# any, goes to its file.
spec_text="$(python3 - "${contract}" "${public_key}" <<'PY'
import json, sys
document = json.load(open(sys.argv[1], encoding="utf-8"))
if document["public_key"] is not None:
    open(sys.argv[2], "w", encoding="ascii").write(document["public_key"])
print(document["prefix"])
print(document["staff"]["compose_project"])
print(document["staff"]["compose_service"])
print(document["zitadel"]["compose_project"])
print(document["zitadel"]["compose_service"])
print(document["zitadel"]["database"])
PY
)"
mapfile -t spec <<<"${spec_text}"
[[ "${#spec[@]}" -eq 6 ]] || { echo "owner-password-export: could not read ${contract}" >&2; exit 1; }
prefix="${spec[0]}"
if [[ ! -s "${public_key}" ]]; then
    echo "owner-password-export: not in its window (the contract has no public key); nothing exported"
    exit 0
fi
openssl pkey -pubin -in "${public_key}" -noout 2>/dev/null || { echo "owner-password-export: the contract's public_key is not a public key" >&2; exit 1; }
name="$(date -u +%F)-owner-password"
# The pinned reference tools/technology-versions.contract.json lists (ledger-dump-export.sh's).
LEDGER_AWS_IMAGE="public.ecr.aws/aws-cli/aws-cli:2.34.39@sha256:9718d8901c16f636fe9d135c52fd5e88d7788f25afee1f95049b15a8e458b474"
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

# ledger-dump-export.sh's `aws --endpoint-url <lakehouse> <args>`; with `-` first, stdin is the body (/tmp/body).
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
exported="$(tr '\t' '\n' <<<"${listing}" | grep -E -- "-owner-password[.]bin\$" || true)"
if [[ -n "${exported}" ]]; then
    printf 'owner-password-export: already exported (%s)\n' "${exported//$'\n'/ }"
    exit 0
fi

# The one running container of a compose service.
container_of() {
    local running found
    running="$(docker ps -q --filter "label=com.docker.compose.project=$1" --filter "label=com.docker.compose.service=$2")"
    mapfile -t found <<<"${running}"
    [[ -n "${running}" ]] || found=()
    [[ "${#found[@]}" -eq 1 ]] || { printf 'owner-password-export: expected one running %s/%s, found %s\n' "$1" "$2" "${#found[@]}" >&2; return 1; }
    printf '%s\n' "${found[0]}"
}
staff_db="$(container_of "${spec[1]}" "${spec[2]}")"
zitadel_db="$(container_of "${spec[3]}" "${spec[4]}")"

# shellcheck disable=SC2016 # expanded by the container's shell, from the container's own env
subjects="$(docker exec -i "${staff_db}" sh -c 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -XAtq -v ON_ERROR_STOP=1' \
    <<<"SELECT zitadel_subject FROM identity.staff")"
mapfile -t subject <<<"${subjects}"
[[ -n "${subjects}" && "${#subject[@]}" -eq 1 ]] || { echo "owner-password-export: the staff ledger holds not exactly one person; nothing exported" >&2; exit 1; }
[[ "${subject[0]}" =~ ^[0-9]+$ ]] || { echo "owner-password-export: the staff subject is not a Zitadel user id" >&2; exit 1; }

# The newest event of that user that carries a hash: its creation, a password change or a rehash on sign-in.
newest="FROM eventstore.events2 WHERE aggregate_type = 'user' AND aggregate_id = :'subject'
  AND event_type IN ('user.human.added', 'user.human.password.changed', 'user.human.password.hash.updated')
  AND coalesce(payload->>'encodedHash', '') <> '' ORDER BY position DESC, in_tx_order DESC LIMIT 1"
zitadel_sql() {
    # shellcheck disable=SC2016 # expanded by the container's shell
    docker exec -i -e ZITADEL_DATABASE="${spec[5]}" "${zitadel_db}" \
        sh -c 'psql -U "$POSTGRES_USER" -d "$ZITADEL_DATABASE" -XAtq -v ON_ERROR_STOP=1 -v subject="$1"' sh "${subject[0]}"
}
shape="$(zitadel_sql <<<"SELECT CASE WHEN payload->>'encodedHash' ~ '^[$]2[aby][$][0-9]{2}[$][./A-Za-z0-9]{53}$' THEN 'bcrypt' ELSE 'other' END ${newest}")"
[[ "${shape}" == "bcrypt" ]] || { printf 'owner-password-export: the newest hash of the staff subject is %s, not bcrypt; nothing exported\n' "${shape:-missing}" >&2; exit 1; }

sealed="$(mktemp)"
zitadel_sql <<<"SELECT payload->>'encodedHash' ${newest}" | tr -d '\n' |
    openssl pkeyutl -encrypt -pubin -inkey "${public_key}" -pkeyopt rsa_padding_mode:oaep \
        -pkeyopt rsa_oaep_md:sha256 -pkeyopt rsa_mgf1_md:sha256 -out "${sealed}"
[[ -s "${sealed}" ]] || { echo "owner-password-export: openssl wrote no ciphertext" >&2; exit 1; }
digest="$(sha256sum "${sealed}" | cut -d ' ' -f 1)"
lakehouse - s3api put-object --bucket "${bucket}" --key "${prefix}${name}.bin" --content-type application/octet-stream \
    --if-none-match '*' --body /tmp/body --output text --query ETag <"${sealed}" >/dev/null
printf 'owner-password-export: wrote %s%s.bin (ciphertext sha256 %s)\n' "${prefix}" "${name}" "${digest}"

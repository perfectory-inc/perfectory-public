#!/usr/bin/env bash
# one-off: until the deploy's `retire-host-identity` lines report `gone` for both projects; the PR after that deploy
# removes this file, its deploy step and its test.
#
# Takes the host's identity runtime away (W130e): the Compose projects identity-platform-runtime (identity-api, its
# database and the issuer relay) and zitadel-platform (Zitadel and its database). Identity serves from AWS: the
# issuer https://id.perfectory.io since 2026-12-10, the identity ledger restored there (identity-ledger, host=aws for
# all five tables), the owner signed in there (#2331), and identity-api in the AWS staff task. Nothing on the host
# signs in through the host's Zitadel any more: the staff plane left with retire-host-staff-plane, Airflow and the
# host Dagster with W136's S3.
#
# Containers only: the two databases' volumes stay, the host's data until the rollback window ends (2026-12-24,
# the host Postgres's last backup and removal, W130 P8). Nothing else is touched. Removing is `docker rm -f`.
#
#     retire-host-identity.sh        prints one line per project; exit 0 unless docker fails
set -Eeuo pipefail

status=0
for project in identity-platform-runtime zitadel-platform; do
  if ! ids="$(docker ps -aq --filter "label=com.docker.compose.project=${project}")"; then
    echo "retire-host-identity ${project}: docker could not list its containers" >&2
    status=1
    continue
  fi
  if [[ -z "${ids}" ]]; then
    echo "retire-host-identity ${project}: gone"
    continue
  fi
  read -r -d '' -a listed <<<"${ids}" || true
  # shellcheck disable=SC2086 # one container id per word
  if docker rm -f ${ids} >/dev/null; then
    echo "retire-host-identity ${project}: removed ${#listed[@]} container(s); volumes kept"
  else
    echo "retire-host-identity ${project}: removal failed" >&2
    status=1
  fi
done
exit "${status}"

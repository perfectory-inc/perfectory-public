#!/usr/bin/env bash
set -Eeuo pipefail

root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FOUNDATION_PLATFORM_COMPOSE_PROJECT="${FOUNDATION_PLATFORM_COMPOSE_PROJECT:-foundation-platform-runtime}"
FOUNDATION_PLATFORM_ENV_FILE="${FOUNDATION_PLATFORM_ENV_FILE:-/etc/foundation-platform/recovery.env}"
# The VWorld key the broker sign-up check asks the live register with on a roster miss (root
# ADR-0550 §5), apart from source-sweep.env so foundation-api reads this key and no other secret.
export FOUNDATION_PLATFORM_VWORLD_LIVE_ENV_FILE="${FOUNDATION_PLATFORM_VWORLD_LIVE_ENV_FILE:-/etc/foundation-platform/vworld-live.env}"
export FOUNDATION_PLATFORM_STATE_ROOT="${FOUNDATION_PLATFORM_STATE_ROOT:-/var/lib/foundation-platform}"
export FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT="${FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT:-${FOUNDATION_PLATFORM_STATE_ROOT}/lakehouse}"
export FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_STATE_ROOT="${FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_STATE_ROOT:-${FOUNDATION_PLATFORM_STATE_ROOT}/remote-lakehouse}"

if [[ "$#" -eq 0 ]]; then
  printf 'usage: foundation-runtime.sh <docker-compose-command> [args...]\n' >&2
  exit 64
fi

if [[ ! -r "${FOUNDATION_PLATFORM_ENV_FILE}" ]]; then
  printf 'Foundation runtime environment file is not readable: %s\n' \
    "${FOUNDATION_PLATFORM_ENV_FILE}" >&2
  exit 66
fi

# What Prometheus and Alertmanager run from, as compose labels (compose.observability.yml): their
# config hash changes with these files and with nothing else, so `up` recreates each only when the
# release changed its files. Every caller of this wrapper computes the same digest, so no other `up`
# sees a change that is not there. Rule tests (*.test.yml) are promtool's, not the server's.
config_digest() {
  local file
  for file in "${root_dir}/infra/observability/$1"/*.yml; do
    [[ "${file}" == *.test.yml ]] || printf '%s\n' "${file##*/}" "$(sha256sum <"${file}")"
  done | sha256sum | cut -c1-16
}
FOUNDATION_PROMETHEUS_CONFIG_DIGEST="$(config_digest prometheus)"
FOUNDATION_ALERTMANAGER_CONFIG_DIGEST="$(config_digest alertmanager)"
export FOUNDATION_PROMETHEUS_CONFIG_DIGEST FOUNDATION_ALERTMANAGER_CONFIG_DIGEST

# Where Postgres keeps its data directory: the named volume, or the SSD bind once the deploy moved it
# (root ADR-0598).
# shellcheck source=postgres-data-source.sh
source "${root_dir}/scripts/deploy/postgres-data-source.sh"
postgres_data_source "${root_dir}"

compose=(
  docker compose
  --project-directory "${root_dir}"
  -f "${root_dir}/docker-compose.yml"
  -f "${root_dir}/compose.recovery.yml"
  --project-name "${FOUNDATION_PLATFORM_COMPOSE_PROJECT}"
  --env-file "${FOUNDATION_PLATFORM_ENV_FILE}"
)

exec "${compose[@]}" "$@"

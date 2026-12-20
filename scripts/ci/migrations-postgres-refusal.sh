#!/usr/bin/env bash
# The one proof that PostgreSQL takes a list of migrations: reads files on stdin and applies them in order, each in
# one transaction as sqlx does (unless it opens with sqlx's no-transaction line), on an empty PostGIS (the image the
# platform compose file runs, MIGRATION_PROOF_IMAGE). Prints the first PostgreSQL refuses on stdout, with its error
# on stderr, and nothing when it takes them all; fails when it cannot run PostgreSQL. Over TCP: the image's init
# server listens on its socket alone. Used by the guards migrations-go-forward-only and migrations-apply-on-postgres.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
container="migrations-postgres-refusal-$$"
command -v docker >/dev/null || { echo "migrations-postgres-refusal: no docker to run PostgreSQL" >&2; exit 1; }
# shellcheck source=tools/container-images.env
source "$root/tools/container-images.env"
bash "$root/scripts/ci/docker-pull.sh" "$MIGRATION_PROOF_IMAGE" >/dev/null
docker run --pull=never -d --rm --name "$container" -e POSTGRES_HOST_AUTH_METHOD=trust "$MIGRATION_PROOF_IMAGE" \
  >/dev/null
trap 'docker rm -f "$container" >/dev/null 2>&1 || true' EXIT
for _ in $(seq 120); do
  docker exec "$container" pg_isready -q -h 127.0.0.1 -U postgres && break
  sleep 1
done
docker exec "$container" pg_isready -q -h 127.0.0.1 -U postgres
while IFS= read -r file; do
  single=--single-transaction first_line=
  IFS= read -r first_line <"$file" || true
  [[ "$first_line" == "-- no-transaction"* ]] && single=
  if ! refusal="$(docker exec -i "$container" psql -q -X -v ON_ERROR_STOP=1 -h 127.0.0.1 -U postgres $single \
    2>&1 >/dev/null <"$file")"; then
    printf '%s\n' "$refusal" | sed "s#^#  $(basename "$file"): #" >&2
    printf '%s\n' "$file"
    exit 0
  fi
done

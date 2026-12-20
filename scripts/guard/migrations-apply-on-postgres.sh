#!/usr/bin/env bash
# Prevents: a migration PostgreSQL refuses reaching main. A worker branch leaves the Postgres integration tests and
# the compose smoke to the push to main, so 20261224100000 (an index over concat_ws, not IMMUTABLE: 42P17) passed its
# branch, failed only on main, and the release build sent it to production's migrate, which stopped every deploy
# (2026-12-21). When a change adds or edits a migration, every migration of that directory as the change leaves it
# is applied in version order on an empty PostGIS (scripts/ci/migrations-postgres-refusal.sh, the one proof the
# guard migrations-go-forward-only uses too); the first PostgreSQL refuses fails the change. It fails when it cannot
# run PostgreSQL. Without a base (CHANGE_SCOPE_BASE) there is nothing to compare and it passes.
set -euo pipefail
prove="${MIGRATIONS_REFUSAL_PROVER:-$(cd "$(dirname "$0")/../ci" && pwd)/migrations-postgres-refusal.sh}"
cd "${1:-$(dirname "$0")/../..}"
base="${CHANGE_SCOPE_BASE:-}"
head="${CHANGE_SCOPE_HEAD:-HEAD}"
if [ -z "$base" ] || [ -z "${base//0/}" ]; then
  echo "OK migrations-apply-on-postgres: no base to compare with"
  exit 0
fi
if ! changes="$(git diff --no-renames --name-only --diff-filter=AM "$base...$head" -- ':(glob)**/migrations/*.sql')"; then
  echo "FAIL migrations-apply-on-postgres: cannot compare $head with base $base" >&2
  exit 1
fi
if [ -z "$changes" ]; then
  echo "OK migrations-apply-on-postgres: no migration added or edited"
  exit 0
fi
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failed=0
for dir in $(printf '%s\n' "$changes" | xargs -n1 dirname | sort -u); do
  area="$work/$(printf '%s' "$dir" | tr '/' '_')"
  mkdir -p "$area"
  git ls-tree --name-only "$head" -- "$dir/" | grep -E '/[0-9]{14}_[^/]*\.sql$' | sort >"$area.list" || true
  while IFS= read -r file; do
    git show "$head:$file" >"$area/$(basename "$file")"
    printf '%s\n' "$area/$(basename "$file")"
  done <"$area.list" >"$area.order"
  if ! refused="$("$prove" <"$area.order")"; then
    echo "FAIL migrations-apply-on-postgres: could not run PostgreSQL to apply $dir" >&2
    failed=1
  elif [ -n "$refused" ]; then
    echo "FAIL migrations-apply-on-postgres: PostgreSQL refuses $dir/$(basename "$refused") (its error above);" \
      "applied in version order on an empty PostGIS as the production runner would" >&2
    failed=1
  else
    applied="$(grep -c . "$area.order" || true)"
    echo "migrations-apply-on-postgres: $dir: $applied migrations applied"
  fi
done
[ "$failed" -eq 0 ] || exit 1
echo "OK migrations-apply-on-postgres"

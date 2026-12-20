#!/usr/bin/env bash
# Prevents: a migration a database already applied changing under it. Production applied
# 20261223140000, main's auto-revert then deleted it, and sqlx refused every deploy of that release
# (VersionMissing). A change may add a migration, never modify, rename or delete one: what must change
# goes in a new numbered migration. Except two files that landed with one version (sqlx keys by the
# number; 20261223140000 had a second file for a while, VersionMismatch): at most one was applied, so
# moving the other to a free version is the fix. And one PostgreSQL refuses as merged: a migration runs in
# one transaction and sqlx records only a success, so no database holds it, and correcting it in place is the
# only fix (2026-12-21: 20261224100000 indexed a STABLE function and every deploy stopped on it). The guard
# proves the refusal itself with the one PostgreSQL proof (scripts/ci/migrations-postgres-refusal.sh): the area's
# migrations as merged, in version order, on an empty PostGIS, and the edited one must be the first refused; it
# fails when it cannot run PostgreSQL. A migration PostgreSQL refuses is kept off main by migrations-apply-on-postgres.
# Without a base (CHANGE_SCOPE_BASE) there is nothing to compare and it passes.
set -euo pipefail
# The one PostgreSQL proof; its self-test puts a stand-in.
refused="${MIGRATIONS_REFUSAL_PROVER:-$(cd "$(dirname "$0")/../ci" && pwd)/migrations-postgres-refusal.sh}"
cd "${1:-$(dirname "$0")/../..}"
base="${CHANGE_SCOPE_BASE:-}"
head="${CHANGE_SCOPE_HEAD:-HEAD}"
if [ -z "$base" ] || [ -z "${base//0/}" ]; then
  echo "OK migrations-go-forward-only: no base to compare with"
  exit 0
fi
if ! changes="$(git diff --no-renames --name-status "$base...$head" -- ':(glob)**/migrations/*.sql')"; then
  echo "FAIL migrations-go-forward-only: cannot compare $head with base $base" >&2
  exit 1
fi
shared="$(git ls-tree -r --name-only "$base" | sed -nE 's#(^|.*/)migrations/([0-9]{14})_[^/]*\.sql$#\2#p' |
  sort | uniq -d | paste -sd' ' -)"
edited="$(printf '%s\n' "$changes" | awk -F'\t' -v shared=" $shared " '
  NF && $1 != "A" { n = split($2, part, "/"); if (index(shared, " " substr(part[n], 1, 14) " ") == 0) print }')"

# The edits PostgreSQL proves no database holds; any other edit stays refused.
unproven=""
while IFS=$'\t' read -r status path; do
  [ -n "$status" ] || continue
  if [ "$status" = M ]; then
    dir="$(dirname "$path")"
    version="$(basename "$path" | cut -c1-14)"
    merged="$(mktemp -d)"
    git ls-tree --name-only "$base" -- "$dir/" | grep -E '/[0-9]{14}_[^/]*\.sql$' | sort |
      awk -F/ -v v="$version" 'substr($NF, 1, 14) <= v' | while IFS= read -r file; do
        git show "$base:$file" >"$merged/$(basename "$file")"
        printf '%s\n' "$merged/$(basename "$file")"
      done >"$merged/.order"
    if first="$("$refused" <"$merged/.order")" && [ "$(basename "$first")" = "$(basename "$path")" ]; then
      echo "migrations-go-forward-only: $path as merged is refused by PostgreSQL, so no database holds it: corrected in place"
      rm -rf "$merged"
      continue
    fi
    rm -rf "$merged"
  fi
  unproven="$unproven$status"$'\t'"$path"$'\n'
done <<<"$edited"
edited="${unproven%$'\n'}"
if [ -n "$edited" ]; then
  printf '%s\n' "$edited" | sed 's/^/  /' >&2
  echo "FAIL migrations-go-forward-only: a merged migration changed. A database that applied it refuses" \
    "the next deploy (sqlx VersionMismatch / VersionMissing): restore it and put the change in a new" \
    "migration (sqlx migrate add --timestamp <intent>); never edit, rename or delete one. Only one" \
    "PostgreSQL refuses as merged may be corrected in place, and this run could not prove that of these." >&2
  exit 1
fi
echo "OK migrations-go-forward-only"

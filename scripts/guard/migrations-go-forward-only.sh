#!/usr/bin/env bash
# Prevents: a migration a database already applied changing under it. Production applied
# 20261223140000, main's auto-revert then deleted it, and sqlx refused every deploy of that release
# (VersionMissing). A change may add a migration, never modify, rename or delete one: what must change
# goes in a new numbered migration. Except two files that landed with one version (sqlx keys by the
# number; 20261223140000 had a second file for a while, VersionMismatch): at most one was applied, so
# moving the other to a free version is the fix.
# And a migration Postgres refuses in every database, which none can have applied: 20261224100000 built an index over
# concat_ws (not IMMUTABLE, 42P17), production's migrate failed and recorded nothing, and its fix edits it.
# Without a base (CHANGE_SCOPE_BASE) there is nothing to compare and it passes.
set -euo pipefail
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
  sort | uniq -d | paste -sd' ' -) 20261224100000"
edited="$(printf '%s\n' "$changes" | awk -F'\t' -v shared=" $shared " '
  NF && $1 != "A" { n = split($2, part, "/"); if (index(shared, " " substr(part[n], 1, 14) " ") == 0) print }')"
if [ -n "$edited" ]; then
  printf '%s\n' "$edited" | sed 's/^/  /' >&2
  echo "FAIL migrations-go-forward-only: a merged migration changed. A database that applied it refuses" \
    "the next deploy (sqlx VersionMismatch / VersionMissing): restore it and put the change in a new" \
    "migration (sqlx migrate add --timestamp <intent>); never edit, rename or delete one." >&2
  exit 1
fi
echo "OK migrations-go-forward-only"

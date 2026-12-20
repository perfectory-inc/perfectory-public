#!/usr/bin/env bash
# Prevents: a migration a database already applied changing under it. 20261223140000 was applied in
# production, auto-reverted on main, then relanded with other content: sqlx refused every deploy after
# (VersionMissing, then VersionMismatch) until the original came back byte for byte. A change may add a
# migration, never modify, rename or delete one: what must change goes in a new numbered migration.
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
edited="$(printf '%s\n' "$changes" | awk -F'\t' 'NF && $1 != "A"')"
if [ -n "$edited" ]; then
  printf '%s\n' "$edited" | sed 's/^/  /' >&2
  echo "FAIL migrations-go-forward-only: a merged migration changed. A database that applied it refuses" \
    "the next deploy (sqlx VersionMismatch / VersionMissing): restore it and put the change in a new" \
    "migration (sqlx migrate add --timestamp <intent>); never edit, rename or delete one." >&2
  exit 1
fi
echo "OK migrations-go-forward-only"

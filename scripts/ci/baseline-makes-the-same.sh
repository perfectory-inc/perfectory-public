#!/usr/bin/env bash
# A new `<version>_baseline.sql` takes the place of the migrations up to its version (foundation_api::migrations), and a
# database that had them never runs it. So it makes the very database they make: the shape, the rights and how many rows.
# The libpq variables name a server with no role of ours.
set -euo pipefail
cd "$(dirname "$0")/../.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# make <database> <file>...: an empty database with the files applied in their order.
make() {
  local database="$1" file
  shift
  createdb "$database"
  for file in "$@"; do
    psql -d "$database" -qX -o /dev/null -v ON_ERROR_STOP=1 --single-transaction -f "$file"
  done
}

# Written out, read back and written out again: Postgres words a condition it was given once otherwise than one it wrote.
holds() {
  local again="$1_again"
  pg_dump -d "$1" --no-owner --schema-only >"$work/$1.sql"
  make "$again" "$work/$1.sql"
  pg_dump -d "$again" --no-owner --schema-only | sed -E '/^\\(un)?restrict /d'
  psql -d "$1" -qXAt <<<"SELECT format('SELECT %L, count(*) FROM %s', oid::regclass, oid::regclass) FROM pg_class
    WHERE relkind = 'r' AND relnamespace::regnamespace::text !~ '^(pg_|information_schema)' ORDER BY oid::regclass::text \gexec"
}

git diff --name-only --no-renames --diff-filter=A origin/main... -- ':(glob)**/migrations/*_baseline.sql' | while read -r baseline; do
  folder="$(dirname "$baseline")"
  area="$(basename "$(dirname "$folder")" | tr - _)"
  mkdir -p "$work/main"
  git archive origin/main -- "$folder" | tar -x -C "$work/main"
  each=("$work/main/$folder"/*.sql)
  after=()
  for file in "$folder"/*.sql; do
    [[ "$file" > "$baseline" && -e "$work/main/$file" ]] && after+=("$file")
  done
  make "${area}_one_by_one" "${each[@]}"
  make "${area}_folded" "$baseline" "${after[@]}"
  holds "${area}_one_by_one" >"$work/one_by_one"
  holds "${area}_folded" >"$work/folded"
  if ! diff -u "$work/one_by_one" "$work/folded"; then
    echo "::error file=$baseline::this does not make the database the migrations it folds make"
    exit 1
  fi
  echo "$baseline makes what ${#each[@]} migrations make"
done

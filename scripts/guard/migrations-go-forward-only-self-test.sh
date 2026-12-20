#!/usr/bin/env bash
# Proves migrations-go-forward-only refuses a change that modifies, renames or deletes a migration,
# in an area or a service, and accepts one that adds a migration, one that edits a migrations README,
# one that changes only files elsewhere, and a run with no base.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"
guard="$(cd "$(dirname "$0")" && pwd)/migrations-go-forward-only.sh"
fixture_root
repo="$FIXTURE_ROOT/repo"
trap 'rm -rf "$FIXTURE_ROOT"' EXIT
mkdir -p "$repo/products/a/migrations" "$repo/platforms/b/services/c/migrations"
fixture_git "$repo" init -q
fixture_git "$repo" config user.email guard@example.invalid
fixture_git "$repo" config user.name guard
commit() {
  fixture_git "$repo" add -A
  fixture_git "$repo" -c commit.gpgsign=false commit -q -m fixture
}
echo 'create table a ();' >"$repo/products/a/migrations/20260101000000_a.sql"
echo 'create table c ();' >"$repo/platforms/b/services/c/migrations/20260101000001_c.sql"
echo notes >"$repo/products/a/migrations/README.md"
echo base >"$repo/README.md"
commit
base="$(fixture_git "$repo" rev-parse HEAD)"

# Starts a pull request from the base, applies "$@", commits it, and runs the guard on it.
expect() {
  local want=$1 label=$2 compare=$3
  shift 3
  fixture_git "$repo" checkout -q --detach "$base"
  (cd "$repo" && "$@")
  commit
  if CHANGE_SCOPE_BASE="$compare" CHANGE_SCOPE_HEAD=HEAD bash "$guard" "$repo" >"$FIXTURE_ROOT/out" 2>&1; then
    got=pass
  else
    got=fail
  fi
  if [ "$got" != "$want" ]; then
    cat "$FIXTURE_ROOT/out" >&2
    echo "FAIL migrations-go-forward-only-self-test: $label: expected $want, got $got" >&2
    exit 1
  fi
}
a=products/a/migrations
c=platforms/b/services/c/migrations

expect pass "a new migration" "$base" \
  sh -c "echo 'create table b ();' >$a/20260102000000_b.sql"
expect pass "a migrations README" "$base" \
  sh -c "echo more >$a/README.md"
expect pass "a change elsewhere" "$base" \
  sh -c 'echo changed >README.md'
expect fail "an edited migration" "$base" \
  sh -c "echo 'create table z ();' >$a/20260101000000_a.sql"
expect fail "an edited service migration" "$base" \
  sh -c "echo 'create table z ();' >$c/20260101000001_c.sql"
expect fail "a renamed migration" "$base" \
  mv "$a/20260101000000_a.sql" "$a/20260103000000_a.sql"
expect fail "a deleted migration" "$base" \
  rm "$a/20260101000000_a.sql"
expect pass "no base" "" \
  sh -c "echo 'create table z ();' >$a/20260101000000_a.sql"
# Two files that landed with one version: moving one to a free version passes, editing another fails.
fixture_git "$repo" checkout -q --detach "$base"
echo 'create table d ();' >"$repo/$a/20260101000000_d.sql"
commit
base="$(fixture_git "$repo" rev-parse HEAD)"
expect pass "a version two files share, moved" "$base" \
  mv "$a/20260101000000_d.sql" "$a/20260105000000_d.sql"
expect fail "a sole version, edited beside a collision" "$base" \
  sh -c "echo 'create table z ();' >$c/20260101000001_c.sql"
echo "OK migrations-go-forward-only-self-test"

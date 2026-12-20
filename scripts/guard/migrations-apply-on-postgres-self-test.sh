#!/usr/bin/env bash
# Proves migrations-apply-on-postgres passes a change PostgreSQL takes (an added or edited migration, in an area or
# a service), a change with no migration, and a run with no base; and fails one adding or editing a migration it
# refuses, one whose earlier migration it refuses, and one it cannot run PostgreSQL for. A stand-in prover refuses a
# file that says so and records what it was given; the guard's own runs PostgreSQL.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"
guard="$(cd "$(dirname "$0")" && pwd)/migrations-apply-on-postgres.sh"
fixture_root
repo="$FIXTURE_ROOT/repo"
trap 'rm -rf "$FIXTURE_ROOT"' EXIT
prover="$FIXTURE_ROOT/prover.sh"
cat >"$prover" <<'PROVER'
#!/usr/bin/env bash
# The stand-in for PostgreSQL: the first file that says "refused"; none to run when the fixture says so.
[ -e "$(dirname "$0")/no-postgres" ] && exit 1
while IFS= read -r file; do
  basename "$file" >>"$(dirname "$0")/given"
  grep -q refused "$file" && { printf '%s\n' "$file"; exit 0; }
done
exit 0
PROVER
chmod +x "$prover"
export MIGRATIONS_REFUSAL_PROVER="$prover"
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
echo base >"$repo/README.md"
commit
base="$(fixture_git "$repo" rev-parse HEAD)"

# Starts a change from the base, applies "$@", commits it, and runs the guard on it.
expect() {
  local want=$1 label=$2 compare=$3
  shift 3
  fixture_git "$repo" checkout -q --detach "$base"
  (cd "$repo" && "$@")
  commit
  rm -f "$FIXTURE_ROOT/given"
  if CHANGE_SCOPE_BASE="$compare" CHANGE_SCOPE_HEAD=HEAD bash "$guard" "$repo" >"$FIXTURE_ROOT/out" 2>&1; then
    got=pass
  else
    got=fail
  fi
  if [ "$got" != "$want" ]; then
    cat "$FIXTURE_ROOT/out" >&2
    echo "FAIL migrations-apply-on-postgres-self-test: $label: expected $want, got $got" >&2
    exit 1
  fi
}
a=products/a/migrations
c=platforms/b/services/c/migrations

expect pass "a new migration PostgreSQL takes" "$base" \
  sh -c "echo 'create table b ();' >$a/20260102000000_b.sql"
# Every migration of the directory, in version order, not the new one alone.
given="$(paste -sd' ' "$FIXTURE_ROOT/given")"
[ "$given" = "20260101000000_a.sql 20260102000000_b.sql" ] || {
  echo "FAIL migrations-apply-on-postgres-self-test: the prover was given $given" >&2
  exit 1
}
expect pass "a change with no migration" "$base" \
  sh -c 'echo changed >README.md'
[ ! -e "$FIXTURE_ROOT/given" ] || {
  echo "FAIL migrations-apply-on-postgres-self-test: a change with no migration ran PostgreSQL" >&2
  exit 1
}
expect pass "no base" "" \
  sh -c "echo 'refused: create index on a (stable_function());' >$a/20260102000000_r.sql"
expect fail "a new migration PostgreSQL refuses" "$base" \
  sh -c "echo 'refused: create index on a (stable_function());' >$a/20260102000000_r.sql"
expect fail "a new service migration PostgreSQL refuses" "$base" \
  sh -c "echo 'refused: create index on c (stable_function());' >$c/20260102000001_r.sql"
expect fail "an edited migration PostgreSQL refuses" "$base" \
  sh -c "echo 'refused: create index on a (stable_function());' >$a/20260101000000_a.sql"
touch "$FIXTURE_ROOT/no-postgres"
expect fail "a new migration no PostgreSQL could apply" "$base" \
  sh -c "echo 'create table b ();' >$a/20260102000000_b.sql"
rm "$FIXTURE_ROOT/no-postgres"
fixture_git "$repo" checkout -q --detach "$base"
echo 'refused: an earlier one' >"$repo/$a/20260101500000_e.sql"
commit
base="$(fixture_git "$repo" rev-parse HEAD)"
expect fail "a new migration after one PostgreSQL refuses" "$base~1" \
  sh -c "echo 'create table b ();' >$a/20260102000000_b.sql"
echo "OK migrations-apply-on-postgres-self-test"

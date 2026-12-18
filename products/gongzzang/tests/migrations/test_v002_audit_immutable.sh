#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$SCRIPT_DIR"
if [ -z "${DATABASE_URL:-}" ] && [ -f .env ]; then
  set -a
  # shellcheck disable=SC1090,SC2312  # the developer's own .env; an unreadable one leaves DATABASE_URL unset
  source <(tr -d '\r' < .env)
  set +a
fi
if [ -z "${DATABASE_URL:-}" ]; then
  echo "ERROR: DATABASE_URL not set" >&2; exit 1
fi
SQLX_BIN="${SQLX_BIN:-sqlx}"
# A probe that answers 1; a failed psql stops the test rather than reading as "absent".
sql_true() {
  local value
  value=$(psql "$DATABASE_URL" -t -A -c "$1") || { echo "FAIL: psql could not run: $1" >&2; exit 1; }
  [ "$value" = 1 ]
}

"$SQLX_BIN" database drop -y >/dev/null 2>&1 || true
"$SQLX_BIN" database create
"$SQLX_BIN" migrate run --source migrations

# 1. All 3 roles exist
for r in gongzzang_app_writer gongzzang_app_reader gongzzang_audit_archiver; do
  if ! sql_true "select 1 from pg_roles where rolname='$r';"; then
    echo "FAIL: role $r missing" >&2; exit 1
  fi
done

# 2. writer cannot UPDATE/DELETE audit_log (revoked)
WRITER_UPD=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_app_writer', 'audit_log', 'UPDATE');")
if [ "$WRITER_UPD" != "f" ]; then
  echo "FAIL: writer has UPDATE on audit_log (expected revoked)" >&2; exit 1
fi
WRITER_DEL=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_app_writer', 'audit_log', 'DELETE');")
if [ "$WRITER_DEL" != "f" ]; then
  echo "FAIL: writer has DELETE on audit_log (expected revoked)" >&2; exit 1
fi

# 3. writer can INSERT audit_log
WRITER_INS=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_app_writer', 'audit_log', 'INSERT');")
if [ "$WRITER_INS" != "t" ]; then
  echo "FAIL: writer cannot INSERT audit_log (expected granted)" >&2; exit 1
fi

# 3b. writer can SELECT audit_log
WRITER_SEL=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_app_writer', 'audit_log', 'SELECT');")
if [ "$WRITER_SEL" != "t" ]; then
  echo "FAIL: writer cannot SELECT audit_log (expected granted)" >&2; exit 1
fi

# 3c. reader has SELECT only on audit_log
READER_SEL=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_app_reader', 'audit_log', 'SELECT');")
if [ "$READER_SEL" != "t" ]; then
  echo "FAIL: reader cannot SELECT audit_log (expected granted)" >&2; exit 1
fi
READER_INS=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_app_reader', 'audit_log', 'INSERT');")
if [ "$READER_INS" != "f" ]; then
  echo "FAIL: reader has INSERT on audit_log (expected denied)" >&2; exit 1
fi

# 4. audit_archiver has SELECT only on audit_log: nothing archives it, so nothing may delete it
ARC_SEL=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_audit_archiver', 'audit_log', 'SELECT');")
if [ "$ARC_SEL" != "t" ]; then
  echo "FAIL: audit_archiver missing SELECT on audit_log" >&2; exit 1
fi
ARC_DEL=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_audit_archiver', 'audit_log', 'DELETE');")
if [ "$ARC_DEL" != "f" ]; then
  echo "FAIL: audit_archiver has DELETE on audit_log with no archive (expected denied)" >&2; exit 1
fi
ARC_INS=$(psql "$DATABASE_URL" -t -A -c "select has_table_privilege('gongzzang_audit_archiver', 'audit_log', 'INSERT');")
if [ "$ARC_INS" != "f" ]; then
  echo "FAIL: audit_archiver has INSERT on audit_log (expected denied)" >&2; exit 1
fi

# 5. Trigger function + 2 triggers exist
if ! sql_true "select 1 from pg_proc where proname='reject_audit_mutation';"; then
  echo "FAIL: function reject_audit_mutation() missing" >&2; exit 1
fi
TRIG_COUNT=$(psql "$DATABASE_URL" -t -A -c "select count(*) from pg_trigger where tgrelid='audit_log'::regclass and tgname like 'trg_audit_no_%';")
if [ "$TRIG_COUNT" != "2" ]; then
  echo "FAIL: expected 2 triggers (no_update, no_delete), got $TRIG_COUNT" >&2; exit 1
fi

# 6. Trigger blocks UPDATE for current connected user (when !=audit_archiver)
# Insert a test row first (as connected user, who is NOT audit_archiver)
psql "$DATABASE_URL" -c "insert into audit_log(id, action, resource_kind, resource_id, correlation_id) values('aud_test12345678901234567890AB', 'test', 'test', 'r1', 'corr_test123456789');"

# Try UPDATE — should fail with SQLSTATE 45000 (i18n-stable; message text may change)
UPDATE_OUTPUT=$(psql "$DATABASE_URL" -v ON_ERROR_STOP=0 -c "update audit_log set action='hacked' where id='aud_test12345678901234567890AB';" 2>&1 || true)
if ! grep -qE 'SQLSTATE 45000|is immutable' <<<"$UPDATE_OUTPUT"; then
  echo "FAIL: UPDATE on audit_log did not raise SQLSTATE 45000. Output: $UPDATE_OUTPUT" >&2
  exit 1
fi

# Try DELETE — should also fail
DELETE_OUTPUT=$(psql "$DATABASE_URL" -v ON_ERROR_STOP=0 -c "delete from audit_log where id='aud_test12345678901234567890AB';" 2>&1 || true)
if ! grep -qE 'SQLSTATE 45000|is immutable' <<<"$DELETE_OUTPUT"; then
  echo "FAIL: DELETE on audit_log did not raise SQLSTATE 45000. Output: $DELETE_OUTPUT" >&2
  exit 1
fi

# 7. No role is exempt from the triggers, not even with the DELETE privilege granted back
psql "$DATABASE_URL" -c "grant delete on audit_log to gongzzang_audit_archiver;"
EXEMPT_OUTPUT=$(psql "$DATABASE_URL" -v ON_ERROR_STOP=0 -c "set role gongzzang_audit_archiver; delete from audit_log where id='aud_test12345678901234567890AB';" 2>&1 || true)
psql "$DATABASE_URL" -c "revoke delete on audit_log from gongzzang_audit_archiver;"
if ! grep -qE 'SQLSTATE 45000|is immutable' <<<"$EXEMPT_OUTPUT"; then
  echo "FAIL: audit_archiver DELETE was not refused by the trigger. Output: $EXEMPT_OUTPUT" >&2; exit 1
fi
REMAINING=$(psql "$DATABASE_URL" -t -A -c "select count(*) from audit_log where id='aud_test12345678901234567890AB';")
if [ "$REMAINING" != "1" ]; then
  echo "FAIL: audit_log row was deleted (count=$REMAINING)" >&2; exit 1
fi

echo "PASS: V002 — 3 roles + audit_log immutable (no role may update or delete)"
exit 0

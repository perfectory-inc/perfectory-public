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
  echo "ERROR: DATABASE_URL not set" >&2
  exit 1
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

EXPECTED_TABLES=(
  listing
  listing_photo
  listing_photo_content_address
  listing_view_event
  analysis_report
  audit_log
  outbox_event
  admin_action
  listing_review_queue
  listing_report
  listing_report_status_history
  featured_content
  system_alert
  listing_status_price_history
  # Sessions, denied tokens, refresh locks and rate windows (owner decision 8: no Valkey).
  web_session
  denied_token
  single_flight_lock
  rate_limit_window
)

for t in "${EXPECTED_TABLES[@]}"; do
  if ! sql_true "select 1 from pg_tables where schemaname='public' and tablename='$t';"; then
    echo "FAIL: missing table $t" >&2
    exit 1
  fi
done

FORBIDDEN_TABLES=(
  "user"
  bookmark_listing
  bookmark_external
  notification
  external_account
  # Old gongzzang tables that held business numbers, documents and search terms beside a person (none read them).
  business_verification_queue
  business_verification_status_history
  search_history
  api_health_check
  parcel_external_data
  pipeline_run
  pipeline_schedule
)

for t in "${FORBIDDEN_TABLES[@]}"; do
  if sql_true "select 1 from pg_tables where schemaname='public' and tablename='$t';"; then
    echo "FAIL: Foundation-owned table (or a person table the member service owns) must not exist in the Gongzzang database: $t" >&2
    exit 1
  fi
done

EXPECTED_COUNT=${#EXPECTED_TABLES[@]}
# A partition (audit_log's months) is its parent's, not a table of its own.
COUNT=$(psql "$DATABASE_URL" -t -A -c "select count(*) from pg_tables t where schemaname='public' and tablename not like '\\_sqlx%' and tablename not in ('spatial_ref_sys') and not exists (select 1 from pg_inherits i where i.inhrelid = format('%I.%I', t.schemaname, t.tablename)::regclass);")
if [ "$COUNT" != "$EXPECTED_COUNT" ]; then
  echo "FAIL: expected exactly $EXPECTED_COUNT RDS tables (excl _sqlx_*, spatial_ref_sys), got $COUNT" >&2
  echo "All public tables:" >&2
  psql "$DATABASE_URL" -c "select tablename from pg_tables where schemaname='public' order by tablename;" >&2
  exit 1
fi

if ! sql_true "select 1 from pg_extension where extname='postgis';"; then
  echo "FAIL: postgis extension not loaded" >&2
  exit 1
fi

IDX_COUNT=$(psql "$DATABASE_URL" -t -A -c "select count(*) from pg_indexes where schemaname='public' and indexname not like '%_pkey';")
if [ "$IDX_COUNT" -lt 18 ]; then
  echo "FAIL: expected at least 18 non-PK indexes across application tables, got $IDX_COUNT" >&2
  exit 1
fi

GEOM_COLUMN_COUNT=$(psql "$DATABASE_URL" -t -A -c "select count(*) from information_schema.columns where table_schema='public' and table_name='listing' and column_name='geom_point';")
if [ "$GEOM_COLUMN_COUNT" != "0" ]; then
  echo "FAIL: listing.geom_point must be absent from baseline schema, got $GEOM_COLUMN_COUNT" >&2
  exit 1
fi

GEOM_INDEX_COUNT=$(psql "$DATABASE_URL" -t -A -c "select count(*) from pg_indexes where schemaname='public' and tablename='listing' and indexname='listing_geom_gist_idx';")
if [ "$GEOM_INDEX_COUNT" != "0" ]; then
  echo "FAIL: listing_geom_gist_idx must be absent from baseline schema, got $GEOM_INDEX_COUNT" >&2
  exit 1
fi

if ! sql_true "select 1 from pg_constraint where conrelid='listing'::regclass and conname='listing_transaction_fields_chk';"; then
  echo "FAIL: listing_transaction_fields_chk missing (V003_01)" >&2
  exit 1
fi

if ! sql_true "select 1 from information_schema.columns where table_schema='public' and table_name='listing_review_queue' and column_name='version' and data_type='bigint' and is_nullable='NO' and column_default='1';"; then
  echo "FAIL: listing_review_queue.version missing or wrong type/nullability/default (V003_02)" >&2
  exit 1
fi

if ! sql_true "select 1 from pg_constraint where conrelid='featured_content'::regclass and conname='featured_content_time_bound_chk';"; then
  echo "FAIL: featured_content_time_bound_chk missing (V003_03)" >&2
  exit 1
fi

# People are the member service's member_id (uuid, no FK); gongzzang keeps no person table.
NON_UUID_PEOPLE=$(psql "$DATABASE_URL" -t -A -c "select count(*) from information_schema.columns where table_schema='public' and (table_name, column_name) in (('listing','owner_id'),('admin_action','admin_id'),('audit_log','actor_id'),('listing_report','handler_id')) and data_type <> 'uuid';")
if [ "$NON_UUID_PEOPLE" != "0" ]; then
  echo "FAIL: person columns must be uuid member ids, $NON_UUID_PEOPLE are not" >&2
  exit 1
fi

# audit_log keeps months: the months ahead exist, a month past retention leaves whole, the days are the rollout's
# (gongzzang-grants-aws.sql replaces audit_log_keep_days() as its owner) and never the API's, and a row is never deleted
# one by one.
if ! sql_true "select 1 from pg_partitioned_table where partrelid = 'audit_log'::regclass;"; then
  echo "FAIL: audit_log must be partitioned by month" >&2
  exit 1
fi
if ! sql_true "select 1 from pg_class where relname = 'audit_log_' || to_char(now() at time zone 'UTC', 'YYYYMM');"; then
  echo "FAIL: this month's audit_log partition is missing" >&2
  exit 1
fi
OLD_MONTH=$(psql "$DATABASE_URL" -t -A -c "select to_char(now() at time zone 'UTC' - interval '3 years', 'YYYYMM');")
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -q -c "select audit_log_month((now() at time zone 'UTC' - interval '3 years')::date);" \
  -c "insert into audit_log (id, action, resource_kind, resource_id, correlation_id, created_at) values ('aud_test_old_month_00000000000', 'test', 'test', 'test', 'cor_test', now() - interval '3 years');"
if psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -q -c "delete from audit_log where id = 'aud_test_old_month_00000000000';" >/dev/null 2>&1; then
  echo "FAIL: an audit_log row must never be deleted" >&2
  exit 1
fi
keep_days() {
  psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -q \
    -c "create or replace function audit_log_keep_days() returns integer language sql stable as 'select $1';"
}
DROPPED=$(psql "$DATABASE_URL" -t -A -c "select audit_log_keep_months();")
if [ "$DROPPED" != "0" ] || ! sql_true "select 1 from pg_class where relname = 'audit_log_$OLD_MONTH';"; then
  echo "FAIL: with no keep days set no audit_log month may leave" >&2
  exit 1
fi
if psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -q -c "set role gongzzang_app_writer;" \
  -c "create or replace function audit_log_keep_days() returns integer language sql stable as 'select 1';" >/dev/null 2>&1; then
  echo "FAIL: the API's role must not set audit_log's keep days" >&2
  exit 1
fi
keep_days 0
if psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -q -c "select audit_log_keep_months();" >/dev/null 2>&1; then
  echo "FAIL: audit_log_keep_months must refuse a keep of zero days" >&2
  exit 1
fi
keep_days 365
DROPPED=$(psql "$DATABASE_URL" -q -t -A -c "set role gongzzang_app_writer;" -c "select audit_log_keep_months();")
if [ "$DROPPED" != "1" ] || sql_true "select 1 from pg_class where relname = 'audit_log_$OLD_MONTH';"; then
  echo "FAIL: the month past retention must leave whole (dropped $DROPPED)" >&2
  exit 1
fi

echo "PASS: full migration chain $EXPECTED_COUNT RDS tables + PostGIS + marker coordinate ownership"

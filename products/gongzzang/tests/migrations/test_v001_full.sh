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
COUNT=$(psql "$DATABASE_URL" -t -A -c "select count(*) from pg_tables where schemaname='public' and tablename not like '\\_sqlx%' and tablename not in ('spatial_ref_sys');")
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

for tbl in business_verification_queue listing_review_queue; do
  EXISTS=$(psql "$DATABASE_URL" -t -A -c "select 1 from information_schema.columns where table_schema='public' and table_name='$tbl' and column_name='version' and data_type='bigint' and is_nullable='NO';")
  if [ "$EXISTS" != "1" ]; then
    echo "FAIL: $tbl.version missing or wrong type/nullability (V003_02)" >&2
    exit 1
  fi

  DEFAULT=$(psql "$DATABASE_URL" -t -A -c "select column_default from information_schema.columns where table_schema='public' and table_name='$tbl' and column_name='version';")
  if [ "$DEFAULT" != "1" ]; then
    echo "FAIL: $tbl.version default expected '1', got '$DEFAULT'" >&2
    exit 1
  fi
done

if ! sql_true "select 1 from pg_constraint where conrelid='featured_content'::regclass and conname='featured_content_time_bound_chk';"; then
  echo "FAIL: featured_content_time_bound_chk missing (V003_03)" >&2
  exit 1
fi

# People are the member service's member_id (uuid, no FK); gongzzang keeps no person table.
NON_UUID_PEOPLE=$(psql "$DATABASE_URL" -t -A -c "select count(*) from information_schema.columns where table_schema='public' and (table_name, column_name) in (('listing','owner_id'),('admin_action','admin_id'),('audit_log','actor_id'),('listing_report','handler_id'),('search_history','user_id')) and data_type <> 'uuid';")
if [ "$NON_UUID_PEOPLE" != "0" ]; then
  echo "FAIL: person columns must be uuid member ids, $NON_UUID_PEOPLE are not" >&2
  exit 1
fi

echo "PASS: full migration chain $EXPECTED_COUNT RDS tables + PostGIS + marker coordinate ownership"

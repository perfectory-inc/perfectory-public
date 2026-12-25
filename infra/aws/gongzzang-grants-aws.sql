-- After every migration (gongzzang.tf, the migrate task's last step), as the migrator, the tables' owner, connected to
-- gongzzang. The writer group is what the API inherits: migrations/20260719000106_db_roles.sql gave it every table's
-- reads and writes then, and later migrations granted their own tables, some narrower (a history only read or
-- appended). A table the migrations granted the writer nothing on gets the same reads and writes here; one they
-- granted keeps what they gave. A partition (audit_log's months) is reached through its parent alone. The web reads
-- and writes the session tables alone. Idempotent.
\set ON_ERROR_STOP on

GRANT USAGE ON SCHEMA public TO gongzzang_app_writer, gongzzang_web;

SELECT format('GRANT SELECT, INSERT, UPDATE, DELETE ON public.%I TO gongzzang_app_writer', c.relname)
FROM pg_class c
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p') AND NOT c.relispartition AND c.relowner = current_user::regrole
  AND c.relname <> '_sqlx_migrations'
  AND NOT has_table_privilege('gongzzang_app_writer', c.oid, 'SELECT, INSERT, UPDATE, DELETE') \gexec
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO gongzzang_app_writer;

GRANT SELECT, INSERT, UPDATE, DELETE ON web_session, denied_token, single_flight_lock, rate_limit_window TO gongzzang_web;

-- audit_log's retention: the days the privacy retention contract gives it (gongzzang.tf --set audit_log_keep_days), in a
-- function only its owner, the migrator, may replace. The API keeps the months by them and cannot shorten them.
SELECT format('CREATE OR REPLACE FUNCTION public.audit_log_keep_days() RETURNS integer LANGUAGE sql STABLE AS %L',
              format('SELECT %s', :'audit_log_keep_days'::integer)) \gexec

-- What audit_log holds, as numbers alone, in this step's log: read once before the table goes, and this goes with it.
SELECT 'audit_log_count ' || json_build_object(
  'rows', count(*), 'first', min(created_at)::date, 'last', max(created_at)::date,
  'accounts', count(DISTINCT resource_id) FILTER (WHERE action LIKE 'auth.%'),
  'kinds', (SELECT json_object_agg(action, n) FROM (SELECT action, count(*) AS n FROM audit_log GROUP BY action) k))
FROM audit_log;

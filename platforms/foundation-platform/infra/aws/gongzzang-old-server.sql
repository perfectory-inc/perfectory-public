-- What the web's database still holds of the server that is gone (products/gongzzang had one until 2026-12-26) and of the
-- web's sessions before packages/web-session: nothing reads or writes any of it. The migrate task's open step runs this
-- once, as the master (gongzzang.tf), and this file leaves with the next change of that task. It says what the server's
-- sign-in record held, and drops nothing if a line is newer than the last task that wrote one.
SET lock_timeout = '10s';
BEGIN;
SELECT to_regclass('public.audit_log') IS NOT NULL AS stands \gset
\if :stands
GRANT gongzzang_migrator TO CURRENT_USER WITH INHERIT TRUE;
SELECT count(*) AS lines, max(created_at) AS newest, coalesce(max(created_at) < '2026-12-26 13:00:00Z', true) AS ended FROM audit_log \gset
\echo old_server audit_log lines :lines newest :newest ended :ended
\if :ended
DROP TABLE audit_log, denied_token, _sqlx_migrations, web_session, single_flight_lock;
DROP FUNCTION audit_log_keep_months(), audit_log_month(date), audit_log_keep_days(), reject_audit_mutation();
DROP DOMAIN lakehouse_complex_id;
DROP EXTENSION postgis;
-- rate_limit_window stays, and the server's roles were given rights on it.
SELECT format('REVOKE ALL ON DATABASE %1$I FROM %2$I; REVOKE ALL ON ALL TABLES IN SCHEMA public FROM %2$I;', current_database(), rolname)
FROM pg_roles WHERE rolname IN ('gongzzang_api', 'gongzzang_app_writer', 'gongzzang_app_reader', 'gongzzang_audit_archiver') \gexec
DROP ROLE gongzzang_api, gongzzang_app_writer, gongzzang_app_reader, gongzzang_audit_archiver;
\endif
REVOKE gongzzang_migrator FROM CURRENT_USER GRANTED BY CURRENT_USER;
\endif
COMMIT;

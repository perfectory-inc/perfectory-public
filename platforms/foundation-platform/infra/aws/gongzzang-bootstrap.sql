-- Gongzzang's database in the platform RDS (owner 2026-12-19, decision 8; contract database.gongzzang_app): its three
-- logins, the group roles its migrations grant to (migrations/20260719000106_db_roles.sql creates them only where
-- they are missing, and the migrator may create no role), and the database, which only they may connect to. The
-- migrator's CREATE on its schema is the next step's (gongzzang.tf, open). The gongzzang migrate task's first step
-- (gongzzang.tf), as the master, connected to `postgres`. Idempotent. psql variable: db_name; the passwords are the
-- environment's (the generated secret's keys, injected by ECS), read with \getenv.
\set ON_ERROR_STOP on
\getenv migrator_password MIGRATOR_PASSWORD
\getenv api_password API_PASSWORD
\getenv web_password WEB_PASSWORD

SELECT 'CREATE ROLE gongzzang_migrator'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'gongzzang_migrator') \gexec
ALTER ROLE gongzzang_migrator WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('gongzzang_migrator', $1) \bind :migrator_password \g

-- The API: every table's rights through the writer group the migrations grant to (inheriting: the grant's option).
SELECT 'CREATE ROLE gongzzang_api'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'gongzzang_api') \gexec
ALTER ROLE gongzzang_api WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('gongzzang_api', $1) \bind :api_password \g
ALTER ROLE gongzzang_api SET statement_timeout = '5s';
ALTER ROLE gongzzang_api SET idle_in_transaction_session_timeout = '60s';

-- The web: the session tables alone (gongzzang-grants-aws.sql).
SELECT 'CREATE ROLE gongzzang_web'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'gongzzang_web') \gexec
ALTER ROLE gongzzang_web WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('gongzzang_web', $1) \bind :web_password \g
ALTER ROLE gongzzang_web SET statement_timeout = '5s';
ALTER ROLE gongzzang_web SET idle_in_transaction_session_timeout = '60s';

SELECT format('CREATE ROLE %I NOLOGIN', name)
FROM unnest(ARRAY['gongzzang_app_writer', 'gongzzang_app_reader', 'gongzzang_audit_archiver']) AS name
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = name) \gexec
GRANT gongzzang_app_writer TO gongzzang_api WITH INHERIT TRUE, SET FALSE;

SELECT format('CREATE DATABASE %I', :'db_name')
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = :'db_name') \gexec
REVOKE ALL ON DATABASE :"db_name" FROM PUBLIC;
GRANT CONNECT ON DATABASE :"db_name" TO gongzzang_migrator, gongzzang_api, gongzzang_web;

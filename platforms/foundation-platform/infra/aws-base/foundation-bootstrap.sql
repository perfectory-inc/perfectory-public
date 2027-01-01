-- The foundation database on RDS: the Bronze ledger's place, with the schema of the
-- data host's `foundation`, made by the same sqlx migrations (the rollout's migrate task runs next).
-- The roles and schemas are the ones the migrations and infra/compose/grant-foundation-runtime.sql name, and the
-- staff console's session role (staff.tf). SUPERUSER, REPLICATION and BYPASSRLS are left out: the RDS master may not name them, a role it
-- creates never has them, and finalize-foundation.sql checks that. Run by the rollout's bootstrap task
-- as the master user, connected to `postgres`, when its definition or a password's version changes
-- (infra/aws-base/foundation-database.tf). CREATE for the migrator is granted before each migration by the
-- migrate task's first step (foundation-migrate-open.sql). Idempotent. psql variable: db_name; the
-- passwords are the environment's (their secrets, injected by ECS), read with \getenv.
-- A service's login carries its own limits (Lakekeeper's production advice, the shape for any service on Postgres): a
-- statement whose caller gave up ends instead of holding one of the service's few connections, and an idle open
-- transaction ends instead of holding its locks and vacuum back. 5s for a member's screen (its callers give up at 5 to
-- 10 s), 2.5s for the staff API (its lock waits answer inside it, static_release.rs). A migration, a load and a daily
-- job carry none: orchestration/tests/test_aws_database_limits.py names each and why.
\set ON_ERROR_STOP on
\getenv migrator_password MIGRATOR_PASSWORD
\getenv runtime_password RUNTIME_PASSWORD
\getenv publisher_password PUBLISHER_PASSWORD
\getenv audit_importer_password AUDIT_IMPORTER_PASSWORD
\getenv dawneer_session_password DAWNEER_SESSION_PASSWORD
\getenv operator_requests_password OPERATOR_REQUESTS_PASSWORD
\getenv reader_password READER_PASSWORD
\getenv staff_password STAFF_PASSWORD
\getenv listing_password LISTING_PASSWORD
\getenv member_password MEMBER_PASSWORD
\getenv member_erase_password MEMBER_ERASE_PASSWORD
\getenv member_import_password MEMBER_IMPORT_PASSWORD
\getenv listing_eraser_password LISTING_ERASER_PASSWORD
\getenv listing_holder_password LISTING_HOLDER_PASSWORD
\getenv listing_import_password LISTING_IMPORT_PASSWORD
\getenv broker_roster_password BROKER_ROSTER_PASSWORD

SELECT format('CREATE DATABASE %I', :'db_name')
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = :'db_name') \gexec
-- The views of who is open cost so much on paper that PostgreSQL would compile each statement that reads them: a second
-- or two of its CPU for an answer that takes a fifth of one.
ALTER DATABASE :"db_name" SET jit = off;

SELECT 'CREATE ROLE foundation_migrator'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_migrator') \gexec
ALTER ROLE foundation_migrator WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_migrator', $1) \bind :migrator_password \g

-- The runtime role, under the name the grants give it (on the data host the collectors connect as it too).
SELECT 'CREATE ROLE foundation_api'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_api') \gexec
ALTER ROLE foundation_api WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_api', $1) \bind :runtime_password \g

-- The loads' role, which reads what the collectors landed (contract database.foundation.reader_username).
SELECT 'CREATE ROLE foundation_reader'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_reader') \gexec
ALTER ROLE foundation_reader WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_reader', $1) \bind :reader_password \g

-- The publisher role: AWS only. The runtime role's rights through its
-- membership (inheriting: the grant's own option, the role itself stays NOINHERIT as finalize checks), and alone
-- the publication revisions' INSERT (foundation-runtime-grants-aws.sql, the migrate task's grants step).
SELECT 'CREATE ROLE foundation_publisher'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_publisher') \gexec
ALTER ROLE foundation_publisher WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_publisher', $1) \bind :publisher_password \g
GRANT foundation_api TO foundation_publisher WITH INHERIT TRUE, SET FALSE;

-- The audit chain's writer, named by the audit migration and the grants. Here it logs in as itself:
-- audit.append checks session_user, and the master may not SET SESSION AUTHORIZATION as the
-- data host's owner does, being no superuser.
SELECT 'CREATE ROLE foundation_audit_importer'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_audit_importer') \gexec
ALTER ROLE foundation_audit_importer WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_audit_importer', $1) \bind :audit_importer_password \g

-- The AWS staff task's foundation-api (contract database.foundation.staff_username):
-- the runtime role's rights through its membership, as the publisher's, and alone what staff ask for and decide
-- (schema staff, infra/compose/grant-foundation-runtime.sql), which no lane run, connected as the runtime role, may write.
SELECT 'CREATE ROLE foundation_staff'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_staff') \gexec
ALTER ROLE foundation_staff WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_staff', $1) \bind :staff_password \g
ALTER ROLE foundation_staff SET statement_timeout = '2500ms';
ALTER ROLE foundation_staff SET idle_in_transaction_session_timeout = '60s';
GRANT foundation_api TO foundation_staff WITH INHERIT TRUE, SET FALSE;

-- The code location's reader of the console's run-now requests (contract database.foundation.operator_requests_username):
-- SELECT on staff.operator_action alone (foundation-runtime-grants-aws.sql).
SELECT 'CREATE ROLE foundation_operator_requests'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_operator_requests') \gexec
ALTER ROLE foundation_operator_requests WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_operator_requests', $1) \bind :operator_requests_password \g

-- The listing service's own login (contract database.foundation.listing_username): the listing
-- schema alone (foundation-runtime-grants-aws.sql), no membership of the runtime role.
SELECT 'CREATE ROLE foundation_listing'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_listing') \gexec
ALTER ROLE foundation_listing WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_listing', $1) \bind :listing_password \g
ALTER ROLE foundation_listing SET statement_timeout = '5s';
ALTER ROLE foundation_listing SET idle_in_transaction_session_timeout = '60s';

-- The member service's own login (contract database.foundation.member_username): the member schema
-- and the broker roster alone (foundation-runtime-grants-aws.sql), no membership of the runtime role.
SELECT 'CREATE ROLE foundation_member'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_member') \gexec
ALTER ROLE foundation_member WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_member', $1) \bind :member_password \g
ALTER ROLE foundation_member SET statement_timeout = '5s';
ALTER ROLE foundation_member SET idle_in_transaction_session_timeout = '60s';

-- The erasure run's login (contract database.foundation.member_erase_username): deletes a left member's erasable rows
-- (foundation-runtime-grants-aws.sql), no membership of any other role.
SELECT 'CREATE ROLE foundation_member_erase'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_member_erase') \gexec
ALTER ROLE foundation_member_erase WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_member_erase', $1) \bind :member_erase_password \g

-- The old Gongzzang members' import's login (contract database.foundation.member_import_username): adds the members it
-- maps (foundation-runtime-grants-aws.sql), no membership of any other role.
SELECT 'CREATE ROLE foundation_member_import'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_member_import') \gexec
ALTER ROLE foundation_member_import WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_member_import', $1) \bind :member_import_password \g

-- The listing side of erasure (contract database.foundation.listing_eraser_username): closes a leaving owner's listings
-- and purges closed ones (foundation-runtime-grants-aws.sql), no membership of any other role.
SELECT 'CREATE ROLE foundation_listing_eraser'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_listing_eraser') \gexec
ALTER ROLE foundation_listing_eraser WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_listing_eraser', $1) \bind :listing_eraser_password \g

-- The daily standing run's listing side (contract database.foundation.listing_holder_username): ends the
-- listings of an office or business that is over (foundation-runtime-grants-aws.sql), no membership of any other role.
SELECT 'CREATE ROLE foundation_listing_holder'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_listing_holder') \gexec
ALTER ROLE foundation_listing_holder WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_listing_holder', $1) \bind :listing_holder_password \g

-- The old Gongzzang listings' import's login (contract database.foundation.listing_import_username): writes listings
-- (foundation-runtime-grants-aws.sql), no membership of any other role.
SELECT 'CREATE ROLE foundation_listing_import'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_listing_import') \gexec
ALTER ROLE foundation_listing_import WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_listing_import', $1) \bind :listing_import_password \g

-- The broker roster's load (contract database.foundation.broker_roster_username): writes the member service's copy of the
-- roster and where a given address is (foundation-runtime-grants-aws.sql), no membership of any other role.
SELECT 'CREATE ROLE foundation_broker_roster'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_broker_roster') \gexec
ALTER ROLE foundation_broker_roster WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('foundation_broker_roster', $1) \bind :broker_roster_password \g

-- The staff console's session login (contract staff.session_username, W130): it owns only its sessions' table below,
-- so the console never migrates.
SELECT 'CREATE ROLE dawneer_session'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'dawneer_session') \gexec
ALTER ROLE dawneer_session WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('dawneer_session', $1) \bind :dawneer_session_password \g
ALTER ROLE dawneer_session SET statement_timeout = '5s';
ALTER ROLE dawneer_session SET idle_in_transaction_session_timeout = '60s';

-- Making a schema the migrator or the session login owns needs the master to be able to act as it (PostgreSQL 16+).
GRANT foundation_migrator TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;
GRANT dawneer_session TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;

\connect :"db_name"
\set ON_ERROR_STOP on
-- The three roles get what PUBLIC has on the data host, where only CONNECT is revoked from PUBLIC:
-- migrations and the runtime make temporary tables (20261015090000 does), so TEMPORARY too.
REVOKE CONNECT, TEMPORARY ON DATABASE :"db_name" FROM PUBLIC;
GRANT CONNECT, TEMPORARY ON DATABASE :"db_name" TO foundation_migrator, foundation_api, foundation_audit_importer,
    foundation_reader, foundation_publisher, foundation_staff, foundation_broker_roster;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_operator_requests;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_listing;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_member;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_member_erase;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_member_import;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_listing_eraser;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_listing_holder;
GRANT CONNECT ON DATABASE :"db_name" TO foundation_listing_import;
GRANT CONNECT ON DATABASE :"db_name" TO dawneer_session;
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO foundation_migrator;
-- PostGIS is not a trusted extension: it is made here, as on the data host, and the migration's
-- CREATE EXTENSION IF NOT EXISTS finds it.
CREATE EXTENSION IF NOT EXISTS postgis;
COMMENT ON EXTENSION postgis IS 'PostGIS geometry and geography spatial types and functions';
CREATE SCHEMA IF NOT EXISTS catalog AUTHORIZATION foundation_migrator;
ALTER SCHEMA catalog OWNER TO foundation_migrator;
CREATE SCHEMA IF NOT EXISTS serving_postgis AUTHORIZATION foundation_migrator;
ALTER SCHEMA serving_postgis OWNER TO foundation_migrator;
GRANT USAGE, CREATE ON SCHEMA catalog, serving_postgis TO foundation_migrator;
-- The console's sign-ins and sessions. The tables are the package's own file (packages/web-session/session.sql), which the
-- caller sends after this one: they are made here, as the login that owns the schema of its name.
CREATE SCHEMA IF NOT EXISTS dawneer_session AUTHORIZATION dawneer_session;
SET ROLE dawneer_session;

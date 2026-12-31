-- The login server's databases on the platform RDS instance (owner 2026-12-04, W127 plan §10: identity on the platform
-- instance for now, Multi-AZ at launch; coordinator 2026-12-08 D2: a fresh Zitadel v4). `zitadel` is Zitadel's own,
-- owned by its login (Zitadel's docs, Database: the user owns its database for `zitadel init`), and `zitadel_config` its
-- configuration's state. SUPERUSER, REPLICATION and BYPASSRLS are left out: the RDS master may not name them (PostgreSQL
-- 16+ refuses even NOSUPERUSER), and a role it creates never has them.
-- Run by the rollout's bootstrap task as the master user, connected to `postgres` (foundation-database.tf).
-- Idempotent. The passwords are the environment's (their secret's keys, injected by ECS), read with \getenv.
\set ON_ERROR_STOP on
\getenv zitadel_password ZITADEL_PASSWORD
\getenv config_password ZITADEL_CONFIG_PASSWORD

-- Zitadel's checklist asks for timeouts and names none: Lakekeeper's numbers, over the longest work Zitadel bounds itself
-- (a projection's transaction, 1 minute; cmd/defaults.yaml). Its init and setup, which migrate, lift the first (identity.tf).
SELECT 'CREATE ROLE zitadel'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'zitadel') \gexec
ALTER ROLE zitadel WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('zitadel', $1) \bind :zitadel_password \g
ALTER ROLE zitadel SET statement_timeout = '5min';
ALTER ROLE zitadel SET idle_in_transaction_session_timeout = '10min';

-- The Zitadel configuration's state login (identity-config.tf): its own database only.
SELECT 'CREATE ROLE zitadel_config'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'zitadel_config') \gexec
ALTER ROLE zitadel_config WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('zitadel_config', $1) \bind :config_password \g

-- Making a database another role owns needs the master to be able to act as it (PostgreSQL 16+).
GRANT zitadel TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;
GRANT zitadel_config TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;

SELECT 'CREATE DATABASE zitadel OWNER zitadel'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'zitadel') \gexec
SELECT 'CREATE DATABASE zitadel_config OWNER zitadel_config'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'zitadel_config') \gexec

-- Only its owner reaches Zitadel's database.
REVOKE CONNECT, TEMPORARY ON DATABASE zitadel FROM PUBLIC;
REVOKE CONNECT, TEMPORARY ON DATABASE zitadel_config FROM PUBLIC;

-- The former identity service's own, which nothing has connected to since foundation-api took its work over
-- (its audit events are in audit.event). These lines go once a deploy has run them.
DROP DATABASE IF EXISTS identity;
DROP ROLE IF EXISTS identity_migrator, identity_api, identity_provisioner, identity_recovery, identity_operations_admin;

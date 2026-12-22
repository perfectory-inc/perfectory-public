-- Identity's two databases on the platform RDS instance (owner 2026-12-04, W127 plan §10: identity on the platform
-- instance for now, Multi-AZ at launch; coordinator 2026-12-08 D2: a fresh Zitadel v4). `zitadel` is Zitadel's own,
-- owned by its login (Zitadel's docs, Database: the user owns its database for `zitadel init`); `identity` is the
-- identity ledger's, with the roles platforms/identity-platform/infra/compose/bootstrap-identity.sql makes on the
-- host. SUPERUSER, REPLICATION and BYPASSRLS are left out: the RDS master may not name them (PostgreSQL 16+ refuses
-- even NOSUPERUSER), a role it creates never has them, and finalize-identity.sql checks that. The identity database's
-- access list is set before each migration by the identity migrate task's first step (identity-migrate-open.sql).
-- Run by the rollout's bootstrap task as the master user, connected to `postgres` (foundation-database.tf).
-- Idempotent. The passwords are the environment's (their secret's keys, injected by ECS), read with \getenv.
\set ON_ERROR_STOP on
\getenv zitadel_password ZITADEL_PASSWORD
\getenv migrator_password IDENTITY_MIGRATOR_PASSWORD
\getenv api_password IDENTITY_API_PASSWORD
\getenv policy_worker_password IDENTITY_POLICY_WORKER_PASSWORD
\getenv provisioner_password IDENTITY_PROVISIONER_PASSWORD
\getenv config_password ZITADEL_CONFIG_PASSWORD

-- Zitadel's checklist asks for timeouts and names none: Lakekeeper's numbers, over the longest work Zitadel bounds itself
-- (a projection's transaction, 1 minute; cmd/defaults.yaml). Its init and setup, which migrate, lift the first (identity.tf).
SELECT 'CREATE ROLE zitadel'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'zitadel') \gexec
ALTER ROLE zitadel WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('zitadel', $1) \bind :zitadel_password \g
ALTER ROLE zitadel SET statement_timeout = '5min';
ALTER ROLE zitadel SET idle_in_transaction_session_timeout = '10min';

SELECT 'CREATE ROLE identity_migrator'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'identity_migrator') \gexec
ALTER ROLE identity_migrator WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('identity_migrator', $1) \bind :migrator_password \g

SELECT 'CREATE ROLE identity_api'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'identity_api') \gexec
ALTER ROLE identity_api WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('identity_api', $1) \bind :api_password \g
ALTER ROLE identity_api SET statement_timeout = '5s';
ALTER ROLE identity_api SET idle_in_transaction_session_timeout = '60s';

SELECT 'CREATE ROLE identity_policy_worker'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'identity_policy_worker') \gexec
ALTER ROLE identity_policy_worker WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('identity_policy_worker', $1) \bind :policy_worker_password \g

SELECT 'CREATE ROLE identity_provisioner'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'identity_provisioner') \gexec
ALTER ROLE identity_provisioner WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('identity_provisioner', $1) \bind :provisioner_password \g

-- The Zitadel configuration's state login (identity-config.tf): its own database only.
SELECT 'CREATE ROLE zitadel_config'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'zitadel_config') \gexec
ALTER ROLE zitadel_config WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;
SELECT pg_temp.set_password('zitadel_config', $1) \bind :config_password \g

-- The two that cannot log in, as on the host (the recovery runbook's role keeps CREATEROLE there).
SELECT 'CREATE ROLE identity_recovery'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'identity_recovery') \gexec
ALTER ROLE identity_recovery WITH NOLOGIN NOINHERIT NOCREATEDB CREATEROLE;

SELECT 'CREATE ROLE identity_operations_admin'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'identity_operations_admin') \gexec
ALTER ROLE identity_operations_admin WITH NOLOGIN NOINHERIT NOCREATEDB NOCREATEROLE;

-- Making a database another role owns needs the master to be able to act as it (PostgreSQL 16+).
GRANT zitadel TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;
GRANT zitadel_config TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;

SELECT 'CREATE DATABASE zitadel OWNER zitadel'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'zitadel') \gexec
SELECT 'CREATE DATABASE identity'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'identity') \gexec
SELECT 'CREATE DATABASE zitadel_config OWNER zitadel_config'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'zitadel_config') \gexec

-- Only its owner reaches Zitadel's database.
REVOKE CONNECT, TEMPORARY ON DATABASE zitadel FROM PUBLIC;
REVOKE CONNECT, TEMPORARY ON DATABASE zitadel_config FROM PUBLIC;
-- The identity ledger's first lock: identity-migrate-open.sql sets its access list before each migration.
REVOKE CONNECT, TEMPORARY ON DATABASE identity FROM PUBLIC;

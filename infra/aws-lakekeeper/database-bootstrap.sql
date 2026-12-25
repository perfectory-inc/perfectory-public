-- The catalog's two logins and databases (infra/aws-lakekeeper/database.tf: on the platform's RDS instance in dev, on
-- the catalog's own instance in prod): the catalog's (Lakekeeper) and authz's (OpenFGA). Each login owns its
-- database and nothing else, with a connection limit, so neither can starve the other or Dagster on a shared
-- instance. Run by the bootstrap task as the instance's master user, connected to `postgres`. Idempotent. Names,
-- limits and passwords come from the task's environment (the passwords from their secrets, injected by ECS), read
-- with \getenv so none is on a command line.
-- The same moves as infra/aws-base/database-bootstrap.sql, which makes Dagster's.
\set ON_ERROR_STOP on
\getenv catalog_user CATALOG_USER
\getenv catalog_db CATALOG_DB
\getenv catalog_limit CATALOG_LIMIT
\getenv catalog_password CATALOG_PASSWORD
\getenv authz_user AUTHZ_USER
\getenv authz_db AUTHZ_DB
\getenv authz_limit AUTHZ_LIMIT
\getenv authz_password AUTHZ_PASSWORD

SELECT format('CREATE ROLE %I LOGIN', :'catalog_user')
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = :'catalog_user') \gexec
SELECT format('CREATE ROLE %I LOGIN', :'authz_user')
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = :'authz_user') \gexec

-- A role this master creates never has SUPERUSER, REPLICATION or BYPASSRLS, and the master may not name them.
ALTER ROLE :"catalog_user" WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE CONNECTION LIMIT :catalog_limit;
SELECT pg_temp.set_password(:'catalog_user', $1) \bind :catalog_password \g
ALTER ROLE :"authz_user" WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE CONNECTION LIMIT :authz_limit;
SELECT pg_temp.set_password(:'authz_user', $1) \bind :authz_password \g

-- A query left behind by a call that gave up ends (no call of either service waits minutes), and so does a transaction
-- left open, which holds a connection and stops vacuum (Lakekeeper's production guide). Each new connection gets them.
-- A migration may run for longer: `lakekeeper migrate` sets its own hour in every transaction, and `openfga migrate`
-- lifts the statement's limit on its connection (authz.tf).
ALTER ROLE :"catalog_user" SET statement_timeout = '5min';
ALTER ROLE :"catalog_user" SET idle_in_transaction_session_timeout = '10min';
ALTER ROLE :"authz_user" SET statement_timeout = '5min';
ALTER ROLE :"authz_user" SET idle_in_transaction_session_timeout = '10min';

-- Handing a database to a role needs the master to be able to act as it (PostgreSQL 16+).
GRANT :"catalog_user" TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;
GRANT :"authz_user" TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;

SELECT format('CREATE DATABASE %I OWNER %I', :'catalog_db', :'catalog_user')
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = :'catalog_db') \gexec
SELECT format('CREATE DATABASE %I OWNER %I', :'authz_db', :'authz_user')
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = :'authz_db') \gexec
ALTER DATABASE :"catalog_db" OWNER TO :"catalog_user";
ALTER DATABASE :"authz_db" OWNER TO :"authz_user";

-- Only its owner connects to each database. The revoke runs as the owner: PUBLIC's default rights are the
-- owner's grant, and a grant is revoked only by its grantor.
SET ROLE :"catalog_user";
REVOKE ALL ON DATABASE :"catalog_db" FROM PUBLIC;
RESET ROLE;
SET ROLE :"authz_user";
REVOKE ALL ON DATABASE :"authz_db" FROM PUBLIC;
RESET ROLE;

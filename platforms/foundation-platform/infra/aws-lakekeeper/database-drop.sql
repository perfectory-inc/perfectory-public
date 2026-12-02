-- A retired environment's two logins and databases on an instance it shared (root ADR-0633: the dev rig's, on the
-- platform's RDS instance; infra/aws-lakekeeper/database-bootstrap.sql made them). Run as the instance's master user,
-- connected to `postgres`, by the environment's bootstrap task definition with this SQL in place of its bootstrap
-- (scripts/deploy/aws-stack.py, before the destroy of the rest). Idempotent: a second run finds nothing.
-- FORCE ends the sessions still open (the catalog and OpenFGA tasks until the destroy stops them).
-- The master is no superuser on RDS: only a database's owner drops it, so each database is dropped as its owner, the
-- role the bootstrap let the master SET (GRANT ... SET TRUE); 2026-12-02 the first drop as the master failed with
-- "must be owner of database lakekeeper_dev". The roles go after, as the master, which made them (its ADMIN option).
\set ON_ERROR_STOP on
\getenv catalog_user CATALOG_USER
\getenv catalog_db CATALOG_DB
\getenv authz_user AUTHZ_USER
\getenv authz_db AUTHZ_DB

-- One statement a column: DROP DATABASE runs outside a transaction, which a multi-statement string would open.
SELECT format('SET ROLE %I', owner.rolname), format('DROP DATABASE %I WITH (FORCE)', database.datname), 'RESET ROLE'
FROM pg_database AS database JOIN pg_roles AS owner ON owner.oid = database.datdba
WHERE database.datname IN (:'catalog_db', :'authz_db') \gexec
DROP ROLE IF EXISTS :"catalog_user";
DROP ROLE IF EXISTS :"authz_user";

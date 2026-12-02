-- A retired environment's two logins and databases on an instance it shared (root ADR-0633: the dev rig's, on the
-- platform's RDS instance; infra/aws-lakekeeper/database-bootstrap.sql made them). Run as the instance's master user,
-- connected to `postgres`, by the environment's bootstrap task definition with this SQL in place of its bootstrap
-- (scripts/deploy/aws-stack.py, before the destroy of the rest). Idempotent: a second run finds nothing.
-- FORCE ends the sessions still open (the catalog and OpenFGA tasks until the destroy stops them).
\set ON_ERROR_STOP on
\getenv catalog_user CATALOG_USER
\getenv catalog_db CATALOG_DB
\getenv authz_user AUTHZ_USER
\getenv authz_db AUTHZ_DB

DROP DATABASE IF EXISTS :"catalog_db" WITH (FORCE);
DROP DATABASE IF EXISTS :"authz_db" WITH (FORCE);
DROP ROLE IF EXISTS :"catalog_user";
DROP ROLE IF EXISTS :"authz_user";

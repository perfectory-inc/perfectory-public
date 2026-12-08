-- The identity migrate task's first step (identity.tf), as the master user connected to `identity`: the database's
-- access list, as on the host (platforms/identity-platform/infra/compose/bootstrap-identity.sql), before each
-- migration. The step pipes this file, then that platform's normalize-identity-database-acl.sql, which reads the
-- allowlist below and grants CREATE on the database to the one role marked for it; finalize-identity.sql (the last
-- step) takes CREATE back. Idempotent.
\set ON_ERROR_STOP on
CREATE TEMP TABLE identity_database_connect_allowlist (
    role_name name NOT NULL PRIMARY KEY,
    migration_create boolean NOT NULL
) ON COMMIT PRESERVE ROWS;
INSERT INTO identity_database_connect_allowlist (role_name, migration_create) VALUES
    ('identity_migrator', true),
    ('identity_api', false),
    ('identity_policy_worker', false),
    ('identity_provisioner', false),
    ('identity_recovery', false),
    ('identity_operations_admin', false);
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE, CREATE ON SCHEMA public TO identity_migrator;

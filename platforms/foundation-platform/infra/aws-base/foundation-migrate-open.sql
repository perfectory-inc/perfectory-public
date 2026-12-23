-- Before every migration: the master lets the migrator create in the foundation
-- database (each step names the database it is connected to, so one file serves every copy of it). The
-- migrations create schemas and trusted extensions; finalize-foundation.sql, the migrate task's last step,
-- takes CREATE back. The first step of the migrate task (foundation-database.tf), as the master, connected to
-- `foundation`. Idempotent.
\set ON_ERROR_STOP on

GRANT CREATE ON DATABASE :"DBNAME" TO foundation_migrator;
GRANT USAGE, CREATE ON SCHEMA public TO foundation_migrator;

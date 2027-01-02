-- The identity service's record of who gave or took which staff right (identity.audit_event) goes into the audit chain as
-- source identity. That service answers on the staff task's loopback alone, so the staff task's foundation-api reads it
-- there and appends its rows under its own role; the audit importer's run cannot reach it.
INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES ('identity', 'foundation_staff', true);

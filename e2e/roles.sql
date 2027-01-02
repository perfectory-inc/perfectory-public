-- What a role may never do in the database a release makes: the append-only ledgers take no rewrite, and a service
-- reads and writes only its own. Run on `foundation`; a rule that does not hold ends the run.
CREATE TEMP TABLE rule (role name, relation text, privilege text, allowed boolean);
INSERT INTO rule VALUES
  ('foundation_api', 'lineage.review_item', 'DELETE', true),
  ('foundation_api', 'staff.lineage_steward_decision', 'SELECT', true),
  ('foundation_staff', 'staff.operator_action', 'INSERT', true),
  ('foundation_staff', 'staff.operator_action', 'UPDATE', false),
  ('foundation_staff', 'staff.data_status', 'UPDATE', false),
  ('foundation_staff', 'staff.lineage_steward_decision', 'INSERT', true),
  ('foundation_staff', 'staff.lineage_steward_decision', 'UPDATE', false),
  ('foundation_staff', 'staff.lineage_steward_decision', 'DELETE', false),
  ('foundation_staff', 'catalog.vector_tile_runtime_manifest', 'SELECT', true),
  ('foundation_publisher', 'catalog.publication_revision', 'INSERT', true),
  ('foundation_publisher', 'catalog.publication_revision', 'UPDATE', false),
  ('foundation_reader', 'collect.landed', 'SELECT', true),
  ('foundation_staff', 'audit.event', 'SELECT', true);
-- The map's releases are the tile bakes' to write, and a load writes nothing.
INSERT INTO rule
SELECT role, format('%I.%I', schemaname, tablename), privilege, false
FROM pg_tables, unnest(ARRAY['foundation_api', 'foundation_reader', 'foundation_staff']) AS role,
     unnest(ARRAY['INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
WHERE schemaname = 'catalog' OR schemaname = 'collect' AND role <> 'foundation_api';
-- What staff ask for and decide is no lane's to write.
INSERT INTO rule
SELECT role, format('%I.%I', schemaname, tablename), privilege, false
FROM pg_tables, unnest(ARRAY['foundation_api', 'foundation_publisher', 'foundation_reader']) AS role,
     unnest(ARRAY['INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
WHERE schemaname = 'staff';
-- An audit row is written by the ledger's own functions, never by a role.
INSERT INTO rule
SELECT role, format('%I.%I', schemaname, tablename), privilege, false
FROM pg_tables, unnest(ARRAY['foundation_staff', 'foundation_audit_importer']) AS role,
     unnest(ARRAY['INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
WHERE schemaname = 'audit';
DO $$
DECLARE broken text;
BEGIN
  SELECT string_agg(format('%s %s on %s should be %s', role, privilege, relation, allowed), '; ') INTO broken
  FROM rule WHERE has_table_privilege(role, relation, privilege) <> allowed;
  IF broken IS NOT NULL THEN RAISE EXCEPTION '%', broken; END IF;
  IF EXISTS (SELECT FROM pg_proc AS f, unnest(ARRAY['foundation_staff', 'foundation_audit_importer']) AS role
             WHERE f.pronamespace = to_regnamespace('audit') AND f.proname = 'record'
               AND has_function_privilege(role, f.oid, 'EXECUTE')) THEN
    RAISE EXCEPTION 'a role may call audit.record itself';
  END IF;
END $$;

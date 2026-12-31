-- What a role may never do in the database a release makes: the append-only ledgers take no rewrite, and a service
-- reads and writes only its own. Run on `foundation`; a rule that does not hold ends the run.
CREATE TEMP TABLE rule (role name, relation text, privilege text, allowed boolean);
INSERT INTO rule VALUES
  ('foundation_api', 'collect.bronze_object', 'INSERT', true),
  ('foundation_api', 'collect.bronze_object', 'DELETE', false),
  ('foundation_api', 'collect.bronze_object_member', 'UPDATE', false),
  ('foundation_api', 'catalog.vector_tile_release', 'SELECT', false),
  ('foundation_reader', 'collect.bronze_object', 'SELECT', true),
  ('foundation_publisher', 'catalog.vector_tile_release', 'INSERT', true),
  ('foundation_publisher', 'catalog.publication_revision', 'UPDATE', false),
  ('foundation_publisher', 'catalog.vector_tile_release', 'DELETE', false),
  ('foundation_staff', 'staff.operator_action', 'UPDATE', false),
  ('foundation_staff', 'staff.data_status', 'UPDATE', false),
  ('foundation_staff', 'staff.lineage_steward_decision', 'DELETE', false),
  ('foundation_staff', 'catalog.vector_tile_release', 'INSERT', false),
  ('foundation_staff', 'staff.operator_action', 'INSERT', true),
  ('foundation_api', 'staff.operator_action', 'INSERT', false),
  ('foundation_api', 'staff.operator_action', 'UPDATE', false),
  ('foundation_api', 'staff.operator_action', 'DELETE', false),
  ('foundation_api', 'staff.operator_action', 'TRUNCATE', false),
  ('foundation_api', 'audit.event', 'SELECT', false),
  ('foundation_staff', 'audit.event', 'SELECT', true);
-- The loads write nothing here.
INSERT INTO rule
SELECT 'foundation_reader', format('%I.%I', schemaname, tablename), privilege, false
FROM pg_tables, unnest(ARRAY['INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
WHERE schemaname IN ('audit', 'catalog', 'collect', 'listing', 'member', 'staff');
-- An old name, which goes with the next release, gives what its table gives.
INSERT INTO rule
SELECT role, format('catalog.%I', viewname), privilege, has_table_privilege(role, format('%I.%I', t.schemaname, tablename), privilege)
FROM pg_views AS v JOIN pg_tables AS t ON tablename = viewname AND t.schemaname IN ('collect', 'staff'),
     unnest(ARRAY['foundation_api', 'foundation_reader', 'foundation_publisher', 'foundation_staff']) AS role,
     unnest(ARRAY['SELECT', 'INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
WHERE v.schemaname = 'catalog';
-- An audit row is written by the ledger's own functions, never by a role.
INSERT INTO rule
SELECT role, format('%I.%I', schemaname, tablename), privilege, false
FROM pg_tables, unnest(ARRAY['foundation_api', 'foundation_staff', 'foundation_audit_importer']) AS role,
     unnest(ARRAY['INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
WHERE schemaname = 'audit';
DO $$
DECLARE broken text;
BEGIN
  SELECT string_agg(format('%s %s on %s should be %s', role, privilege, relation, allowed), '; ') INTO broken
  FROM rule WHERE has_table_privilege(role, relation, privilege) <> allowed;
  IF broken IS NOT NULL THEN RAISE EXCEPTION '%', broken; END IF;
  IF EXISTS (SELECT FROM pg_proc AS f, unnest(ARRAY['foundation_api', 'foundation_staff', 'foundation_audit_importer']) AS role
             WHERE f.pronamespace = to_regnamespace('audit') AND f.proname = 'record'
               AND has_function_privilege(role, f.oid, 'EXECUTE')) THEN
    RAISE EXCEPTION 'a role may call audit.record itself';
  END IF;
END $$;

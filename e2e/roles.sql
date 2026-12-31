-- What a role may never do in the database a release makes: the append-only ledgers take no rewrite, and a service
-- reads and writes only its own. Run on `foundation`; a rule that does not hold ends the run.
CREATE TEMP TABLE rule (role name, relation text, privilege text, allowed boolean);
INSERT INTO rule VALUES
  ('foundation_api', 'catalog.industrial_complex', 'SELECT', true),
  ('foundation_staff', 'catalog.operator_action', 'INSERT', true),
  ('foundation_api', 'catalog.operator_action', 'INSERT', false),
  ('foundation_api', 'catalog.operator_action', 'UPDATE', false),
  ('foundation_api', 'catalog.operator_action', 'DELETE', false),
  ('foundation_api', 'catalog.operator_action', 'TRUNCATE', false),
  ('foundation_api', 'audit.event', 'SELECT', true);
-- An audit row is written by the ledger's own functions, never by a role.
INSERT INTO rule
SELECT role, format('%I.%I', schemaname, tablename), privilege, false
FROM pg_tables, unnest(ARRAY['foundation_api', 'foundation_audit_importer']) AS role,
     unnest(ARRAY['INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
WHERE schemaname = 'audit';
DO $$
DECLARE broken text;
BEGIN
  SELECT string_agg(format('%s %s on %s should be %s', role, privilege, relation, allowed), '; ') INTO broken
  FROM rule WHERE has_table_privilege(role, relation, privilege) <> allowed;
  IF broken IS NOT NULL THEN RAISE EXCEPTION '%', broken; END IF;
  IF EXISTS (SELECT FROM pg_proc AS f, unnest(ARRAY['foundation_api', 'foundation_audit_importer']) AS role
             WHERE f.pronamespace = to_regnamespace('audit') AND f.proname = 'record'
               AND has_function_privilege(role, f.oid, 'EXECUTE')) THEN
    RAISE EXCEPTION 'a role may call audit.record itself';
  END IF;
END $$;

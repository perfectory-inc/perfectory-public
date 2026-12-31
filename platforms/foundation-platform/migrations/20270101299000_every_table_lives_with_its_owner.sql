-- The ledger of what the sources gave is the collectors' (schema collect), and what staff asked for, decided and are told
-- is the console's (schema staff). The tables move whole, with their rows, indexes, constraints and triggers: no row is
-- written again. The release before this one reads and writes them by their old names, which are views until the next.
SET LOCAL lock_timeout = '10s';

CREATE SCHEMA staff;

-- squawk's ban-set-schema: every reader moves in this same change, and the old names stay as views (below).
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.source_catalog SET SCHEMA collect;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.ingestion_run SET SCHEMA collect;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.bronze_object SET SCHEMA collect;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.bronze_object_measurement SET SCHEMA collect;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.bronze_object_member SET SCHEMA collect;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.bronze_object_version SET SCHEMA collect;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.operator_action SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.data_status SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_steward_decision SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_steward_approval SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_steward_fold SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_review_item SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_review_claim SET SCHEMA staff;

-- Their triggers' functions go with them, and name the tables where they are now. Only triggers call them.
-- squawk-ignore ban-set-schema
ALTER FUNCTION catalog.keep_replaced_bronze_object() SET SCHEMA collect;
CREATE OR REPLACE FUNCTION collect.keep_replaced_bronze_object() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND NEW IS NOT DISTINCT FROM OLD THEN
        RETURN NULL;
    END IF;
    INSERT INTO collect.bronze_object_version
        (bronze_object_id, source_catalog_id, dedupe_key, change, prior_row)
    VALUES (OLD.id, OLD.source_catalog_id, OLD.dedupe_key, lower(TG_OP), to_jsonb(OLD));
    RETURN NULL;
END;
$$;

-- squawk-ignore ban-set-schema
ALTER FUNCTION catalog.check_bronze_object_members_complete() SET SCHEMA collect;
CREATE OR REPLACE FUNCTION collect.check_bronze_object_members_complete() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    broken uuid;
BEGIN
    IF TG_TABLE_NAME = 'bronze_object_member' THEN
        SELECT measurement.id INTO broken
          FROM (SELECT DISTINCT measurement_id FROM inserted_members) AS touched
          JOIN collect.bronze_object_measurement AS measurement
            ON measurement.id = touched.measurement_id
         WHERE COALESCE(measurement.member_count, 0) <> (
                   SELECT count(*) FROM collect.bronze_object_member AS member
                    WHERE member.measurement_id = measurement.id)
         LIMIT 1;
    ELSIF COALESCE(NEW.member_count, 0) <> (
              SELECT count(*) FROM collect.bronze_object_member AS member
               WHERE member.measurement_id = NEW.id) THEN
        broken := NEW.id;
    END IF;
    IF broken IS NOT NULL THEN
        RAISE EXCEPTION 'measurement % does not hold the members it counts', broken
            USING ERRCODE = '23514';
    END IF;
    RETURN NULL;
END;
$$;

-- squawk-ignore ban-set-schema
ALTER FUNCTION catalog.guard_lineage_steward_approval() SET SCHEMA staff;
CREATE OR REPLACE FUNCTION staff.guard_lineage_steward_approval() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    decider text;
    needs_approval boolean;
BEGIN
    SELECT decided_by, requires_approval INTO decider, needs_approval
    FROM staff.lineage_steward_decision
    WHERE decision_id = NEW.decision_id;
    IF NOT needs_approval THEN
        RAISE EXCEPTION 'decision % does not require approval', NEW.decision_id
            USING ERRCODE = '23514';
    END IF;
    IF decider = NEW.approved_by THEN
        RAISE EXCEPTION 'the decider of % cannot approve it', NEW.decision_id
            USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END;
$$;

-- squawk-ignore ban-set-schema
ALTER FUNCTION catalog.operator_action_arguments(staff.operator_action) SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER FUNCTION catalog.operator_action_is_answered_once() SET SCHEMA staff;
CREATE OR REPLACE FUNCTION staff.operator_action_is_answered_once() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP IN ('DELETE', 'TRUNCATE') THEN
        RAISE EXCEPTION 'staff.operator_action is append-only: no row is removed'
            USING ERRCODE = 'restrict_violation';
    END IF;
    IF OLD.consumed_at IS NOT NULL THEN
        RAISE EXCEPTION 'staff.operator_action % was answered already', OLD.id
            USING ERRCODE = 'restrict_violation';
    END IF;
    IF (NEW.id, NEW.job_id, NEW.action, NEW.drop_pending, NEW.actor, NEW.reason, NEW.requested_at, NEW.expires_at,
        NEW.window_start, NEW.window_end, NEW.edition, NEW.lanes, NEW.generation)
        IS DISTINCT FROM
       (OLD.id, OLD.job_id, OLD.action, OLD.drop_pending, OLD.actor, OLD.reason, OLD.requested_at, OLD.expires_at,
        OLD.window_start, OLD.window_end, OLD.edition, OLD.lanes, OLD.generation) THEN
        RAISE EXCEPTION 'staff.operator_action %: only consumed_at and outcome are filled, once', OLD.id
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END;
$$;

-- squawk-ignore ban-set-schema
ALTER FUNCTION catalog.operator_action_is_audited() SET SCHEMA staff;
CREATE OR REPLACE FUNCTION staff.operator_action_is_audited() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM audit.record(
            gen_random_uuid(), NEW.requested_at, 'dawneer', 'operator_action:' || NEW.id || ':requested',
            'operator_action.' || NEW.action, 'execute', 'staff',
            CASE WHEN NEW.actor ~ '^[0-9]+$' THEN NULL ELSE NEW.actor::uuid END,
            CASE WHEN NEW.actor ~ '^[0-9]+$' THEN NEW.actor END, NULL, true, NULL,
            CASE WHEN NEW.job_id = 'by_pnu_lane_cutover' THEN 'lane' ELSE 'job' END,
            CASE WHEN NEW.job_id = 'by_pnu_lane_cutover' THEN coalesce(NEW.lanes, NEW.job_id) ELSE NEW.job_id END,
            NULL, staff.operator_action_arguments(NEW), NEW.reason, 'api', NEW.id::text, 'requested', NULL, NEW.id);
    ELSIF OLD.consumed_at IS NULL AND NEW.consumed_at IS NOT NULL THEN
        PERFORM audit.record(
            gen_random_uuid(), NEW.consumed_at, 'dawneer', 'operator_action:' || NEW.id || ':answered',
            'operator_action.' || NEW.action, 'execute', 'system', NULL, NULL, NULL, false, NULL,
            CASE WHEN NEW.job_id = 'by_pnu_lane_cutover' THEN 'lane' ELSE 'job' END,
            CASE WHEN NEW.job_id = 'by_pnu_lane_cutover' THEN coalesce(NEW.lanes, NEW.job_id) ELSE NEW.job_id END,
            NULL, jsonb_build_object('outcome', NEW.outcome), NULL, 'api', NEW.id::text, 'succeeded', NULL, NEW.id);
    END IF;
    RETURN NULL;
END;
$$;

-- A table that is only ever added to refuses a change by the one function that says so, not by one of each table's own.
CREATE OR REPLACE FUNCTION audit.refuse_change() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    RAISE EXCEPTION '% is append-only: no row is rewritten or removed', TG_TABLE_SCHEMA || '.' || TG_TABLE_NAME
        USING ERRCODE = 'restrict_violation';
END;
$$;
-- squawk-ignore ban-drop-trigger -- each is made again on the next line, in this transaction
DROP TRIGGER seen_append_only ON collect.seen;
CREATE TRIGGER seen_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON collect.seen
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
-- squawk-ignore ban-drop-trigger
DROP TRIGGER bronze_object_measurement_append_only ON collect.bronze_object_measurement;
CREATE TRIGGER bronze_object_measurement_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON collect.bronze_object_measurement
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
-- squawk-ignore ban-drop-trigger
DROP TRIGGER bronze_object_member_append_only ON collect.bronze_object_member;
CREATE TRIGGER bronze_object_member_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON collect.bronze_object_member
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
-- squawk-ignore ban-drop-trigger
DROP TRIGGER bronze_object_version_append_only ON collect.bronze_object_version;
CREATE TRIGGER bronze_object_version_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON collect.bronze_object_version
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
-- squawk-ignore ban-drop-trigger
DROP TRIGGER lineage_steward_decision_append_only ON staff.lineage_steward_decision;
CREATE TRIGGER lineage_steward_decision_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON staff.lineage_steward_decision
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
-- squawk-ignore ban-drop-trigger
DROP TRIGGER lineage_steward_approval_append_only ON staff.lineage_steward_approval;
CREATE TRIGGER lineage_steward_approval_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON staff.lineage_steward_approval
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
-- squawk-ignore ban-drop-trigger
DROP TRIGGER lineage_steward_fold_append_only ON staff.lineage_steward_fold;
CREATE TRIGGER lineage_steward_fold_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON staff.lineage_steward_fold
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
-- squawk-ignore ban-drop-function
DROP FUNCTION collect.seen_is_append_only();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.reject_bronze_object_member_mutation();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.reject_steward_record_mutation();

-- The old names, for the release that still runs while this one starts. They go with the next.
CREATE VIEW catalog.source_catalog AS SELECT * FROM collect.source_catalog;
CREATE VIEW catalog.ingestion_run AS SELECT * FROM collect.ingestion_run;
CREATE VIEW catalog.bronze_object AS SELECT * FROM collect.bronze_object;
CREATE VIEW catalog.bronze_object_measurement AS SELECT * FROM collect.bronze_object_measurement;
CREATE VIEW catalog.bronze_object_member AS SELECT * FROM collect.bronze_object_member;
CREATE VIEW catalog.bronze_object_version AS SELECT * FROM collect.bronze_object_version;
CREATE VIEW catalog.operator_action AS SELECT * FROM staff.operator_action;
CREATE VIEW catalog.data_status AS SELECT * FROM staff.data_status;
CREATE VIEW catalog.lineage_steward_decision AS SELECT * FROM staff.lineage_steward_decision;
CREATE VIEW catalog.lineage_steward_approval AS SELECT * FROM staff.lineage_steward_approval;
CREATE VIEW catalog.lineage_steward_fold AS SELECT * FROM staff.lineage_steward_fold;
CREATE VIEW catalog.lineage_review_item AS SELECT * FROM staff.lineage_review_item;
CREATE VIEW catalog.lineage_review_claim AS SELECT * FROM staff.lineage_review_claim;

-- A new view holds what the schema's default privileges give, which is more than its table's grants: that goes first. The
-- grants step runs after every migration, so until then whoever holds a moved table holds its old name's view alike, and
-- may name the schema it is in now, as its triggers do.
DO $$
DECLARE
    held record;
BEGIN
    FOR held IN
        SELECT DISTINCT c.oid::regclass AS name, a.grantee::regrole AS role
          FROM pg_class c, aclexplode(c.relacl) a
         WHERE c.relkind = 'v' AND c.relnamespace = 'catalog'::regnamespace AND a.grantee NOT IN (0, c.relowner)
           AND (to_regclass('collect.' || c.relname) IS NOT NULL OR to_regclass('staff.' || c.relname) IS NOT NULL)
    LOOP
        EXECUTE format('REVOKE ALL ON %s FROM %s', held.name, held.role);
    END LOOP;
    FOR held IN
        SELECT c.relname AS name, c.relnamespace::regnamespace AS place, a.grantee::regrole AS role, a.privilege_type AS privilege
          FROM pg_class c, aclexplode(c.relacl) a
         WHERE c.relkind = 'r' AND a.grantee NOT IN (0, c.relowner)
           AND c.relnamespace IN ('collect'::regnamespace, 'staff'::regnamespace)
           AND to_regclass('catalog.' || c.relname) IS NOT NULL
    LOOP
        EXECUTE format('GRANT %s ON catalog.%I TO %s', held.privilege, held.name, held.role);
        EXECUTE format('GRANT USAGE ON SCHEMA %s TO %s', held.place, held.role);
    END LOOP;
END;
$$;

-- What staff ask for, decide and are told is the console's (schema staff), and the list of what the lineage leaves to them
-- is the lanes' (schema lineage), which put it in place anew: a lane cannot reach what a person decided. The tables move
-- whole, with their rows, indexes, constraints and triggers. The release before this one reads and writes them by their
-- old names, which are views until the next.
SET LOCAL lock_timeout = '10s';

CREATE SCHEMA staff;
CREATE SCHEMA lineage;

-- squawk's ban-set-schema: every reader moves in this same change, and the old names stay as views (below).
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.operator_action SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.data_status SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_steward_decision SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_steward_approval SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_review_claim SET SCHEMA staff;
-- squawk-ignore ban-set-schema
ALTER TABLE catalog.lineage_review_item SET SCHEMA lineage;
-- squawk-ignore renaming-table
ALTER TABLE lineage.lineage_review_item RENAME TO review_item;

-- Their triggers' functions go with them, and name the tables where they are now. Only triggers call them.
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

-- A decision holds what it was made on, so a lineage built again from nothing takes it back without the list, which has
-- let the item go by then: the linked candidate's relation, and the two editions the lineage was between.
ALTER TABLE staff.lineage_steward_decision ADD COLUMN relation text, ADD COLUMN from_snapshot_id text,
    ADD COLUMN to_snapshot_id text;

-- squawk-ignore ban-drop-trigger -- made again below, in this transaction
DROP TRIGGER lineage_steward_decision_append_only ON staff.lineage_steward_decision;
-- squawk-ignore ban-drop-trigger -- as above
DROP TRIGGER lineage_steward_approval_append_only ON staff.lineage_steward_approval;
-- Of the decisions made before, those whose item still says what they were made on. Another's evidence has changed: no
-- reader of the lineage takes it.
UPDATE staff.lineage_steward_decision AS d
   SET from_snapshot_id = i.from_snapshot_id, to_snapshot_id = i.to_snapshot_id,
       relation = (SELECT c->>'relation' FROM jsonb_path_query(i.candidates_json::jsonb, '$[*]') AS c
                    WHERE c->>'predecessor_pnu' = d.predecessor_code LIMIT 1)
  FROM lineage.review_item AS i
 WHERE i.item_id = d.item_id AND i.evidence_etag = d.evidence_etag AND d.unit = 'parcel';
CREATE TRIGGER lineage_steward_decision_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON staff.lineage_steward_decision
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();
CREATE TRIGGER lineage_steward_approval_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON staff.lineage_steward_approval
    FOR EACH STATEMENT EXECUTE FUNCTION audit.refuse_change();

-- The old names, for the release that still runs while this one starts. They go with the next.
CREATE VIEW catalog.operator_action AS SELECT * FROM staff.operator_action;
CREATE VIEW catalog.data_status AS SELECT * FROM staff.data_status;
CREATE VIEW catalog.lineage_steward_decision AS SELECT * FROM staff.lineage_steward_decision;
CREATE VIEW catalog.lineage_steward_approval AS SELECT * FROM staff.lineage_steward_approval;
CREATE VIEW catalog.lineage_review_claim AS SELECT * FROM staff.lineage_review_claim;
CREATE VIEW catalog.lineage_review_item AS SELECT * FROM lineage.review_item;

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
           AND (c.relname = 'lineage_review_item' OR to_regclass('staff.' || c.relname) IS NOT NULL)
    LOOP
        EXECUTE format('REVOKE ALL ON %s FROM %s', held.name, held.role);
    END LOOP;
    FOR held IN
        SELECT CASE c.relname WHEN 'review_item' THEN 'lineage_review_item' ELSE c.relname END AS name,
               c.relnamespace::regnamespace AS place, a.grantee::regrole AS role, a.privilege_type AS privilege
          FROM pg_class c, aclexplode(c.relacl) a
         WHERE c.relkind = 'r' AND a.grantee NOT IN (0, c.relowner)
           AND c.relnamespace IN ('staff'::regnamespace, 'lineage'::regnamespace)
    LOOP
        EXECUTE format('GRANT %s ON catalog.%I TO %s', held.privilege, held.name, held.role);
        EXECUTE format('GRANT USAGE ON SCHEMA %s TO %s', held.place, held.role);
    END LOOP;
END;
$$;

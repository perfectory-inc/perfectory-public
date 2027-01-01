-- Staff are named by one number everywhere: the one they sign in as. The review of parcel lineage and the operator's
-- requests named them by the number of an account table of their own, which goes.
--
-- The release before this one cannot record a review or a claim on these columns; nothing else it does reads them.
SET LOCAL lock_timeout = '10s';

-- "Not the one who decided" is asked of two numbers of one kind. A decision still waiting for its second person would be
-- compared with a number of the other, so there must be none.
DO $$
DECLARE
    waiting bigint;
BEGIN
    LOCK TABLE catalog.lineage_steward_decision, catalog.lineage_steward_approval IN SHARE ROW EXCLUSIVE MODE;
    SELECT count(*) INTO waiting FROM catalog.lineage_steward_decision d
     WHERE d.requires_approval
       AND NOT EXISTS (SELECT FROM catalog.lineage_steward_approval a WHERE a.decision_id = d.decision_id)
       AND NOT EXISTS (SELECT FROM catalog.lineage_steward_decision s WHERE s.supersedes_decision_id = d.decision_id);
    IF waiting > 0 THEN
        RAISE EXCEPTION '% lineage decisions wait for a second person: settle them before staff change numbers', waiting;
    END IF;
END
$$;

-- A claim holds an item for minutes and is taken again with one click.
DELETE FROM catalog.lineage_review_claim;
-- squawk-ignore changing-column-type -- few rows, asked by staff alone
ALTER TABLE catalog.lineage_review_claim ALTER COLUMN claimed_by TYPE text;
-- squawk-ignore changing-column-type -- as above
ALTER TABLE catalog.lineage_steward_decision ALTER COLUMN decided_by TYPE text;
-- squawk-ignore changing-column-type -- as above
ALTER TABLE catalog.lineage_steward_approval ALTER COLUMN approved_by TYPE text;

CREATE OR REPLACE FUNCTION catalog.guard_lineage_steward_approval() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, catalog, pg_temp AS $$
DECLARE
    decider text;
    needs_approval boolean;
BEGIN
    SELECT decided_by, requires_approval INTO decider, needs_approval
    FROM catalog.lineage_steward_decision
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

-- The requests of before keep the number they were made with.
-- squawk-ignore ban-drop-constraint
ALTER TABLE catalog.operator_action DROP CONSTRAINT operator_action_actor_is_a_staff_account;
ALTER TABLE catalog.operator_action ADD CONSTRAINT operator_action_actor_is_a_staff_account CHECK (
    actor ~ '^([0-9]+|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$') NOT VALID;

CREATE OR REPLACE FUNCTION catalog.operator_action_is_audited() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = audit, catalog, pg_temp AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM audit.record(
            gen_random_uuid(), NEW.requested_at, 'dawneer', 'operator_action:' || NEW.id || ':requested',
            'operator_action.' || NEW.action, 'execute', 'staff',
            CASE WHEN NEW.actor ~ '^[0-9]+$' THEN NULL ELSE NEW.actor::uuid END,
            CASE WHEN NEW.actor ~ '^[0-9]+$' THEN NEW.actor END, NULL, true, NULL,
            CASE WHEN NEW.job_id = 'by_pnu_lane_cutover' THEN 'lane' ELSE 'job' END,
            CASE WHEN NEW.job_id = 'by_pnu_lane_cutover' THEN coalesce(NEW.lanes, NEW.job_id) ELSE NEW.job_id END,
            NULL, catalog.operator_action_arguments(NEW), NEW.reason, 'api', NEW.id::text, 'requested', NULL, NEW.id);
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

-- What one staff member did is asked by their number.
CREATE INDEX event_actor_subject_idx ON audit.event (actor_subject, seq DESC) WHERE actor_subject IS NOT NULL;

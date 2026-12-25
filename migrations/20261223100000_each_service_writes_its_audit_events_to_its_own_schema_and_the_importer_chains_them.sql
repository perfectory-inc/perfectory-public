-- The listing and member services write their audit events to their own schema, in the transaction of the write or
-- read they audit, as every service writes only its own schema (scale-ledger S82): listing.audit_event and
-- member.audit_event, each through its door (listing.audit, member.audit: audit.append's arguments) that holds a role to
-- the sources it may write (its audit_writer rows, as audit.source holds the chain's). The chain takes them through
-- audit.chain_service_events alone, which the audit importer runs: it marks a batch of unchained rows chained and
-- records each in the same statement, the source the door bound and the actor verified as that source verifies it. No
-- role becomes a writer of these sources through audit.append, so no file the importer reads can carry one. The
-- services lose audit.append (infra/aws/foundation-runtime-grants-aws.sql); their audit.source rows stay, that table
-- being append-only, and no one may use them.

-- listing ------------------------------------------------------------------------------------------------------------

CREATE TABLE listing.audit_writer (
    source text NOT NULL,
    writer_role text NOT NULL,
    PRIMARY KEY (source, writer_role)
);

INSERT INTO listing.audit_writer (source, writer_role) VALUES
    ('listing', 'foundation_listing'),
    ('erasure', 'foundation_listing_eraser');

CREATE TABLE listing.audit_event (
    event_id uuid PRIMARY KEY,
    occurred_at timestamptz NOT NULL,
    source text NOT NULL,
    source_event_id text NOT NULL,
    action text NOT NULL,
    operation text NOT NULL,
    actor_kind text NOT NULL,
    actor_staff_id uuid,
    actor_subject text,
    actor_external text,
    actor_verified boolean NOT NULL,
    on_behalf_of text,
    object_type text NOT NULL,
    object_id text NOT NULL,
    before jsonb,
    after jsonb,
    reason text,
    applied_via_kind text,
    applied_via_ref text,
    result text NOT NULL,
    error text,
    change_id uuid,
    chained_at timestamptz,
    UNIQUE (source, source_event_id)
);

CREATE INDEX audit_event_unchained ON listing.audit_event (occurred_at, event_id) WHERE chained_at IS NULL;

CREATE FUNCTION listing.audit_event_is_append_only() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    -- The importer marks a row chained once; nothing else changes and nothing leaves.
    IF TG_OP = 'UPDATE' AND OLD.chained_at IS NULL AND NEW.chained_at IS NOT NULL
       AND (to_jsonb(NEW) - 'chained_at') = (to_jsonb(OLD) - 'chained_at') THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'an audit event is appended once and only marked chained'
        USING ERRCODE = 'insufficient_privilege';
END;
$$;

CREATE TRIGGER audit_event_is_append_only BEFORE UPDATE OR DELETE ON listing.audit_event
    FOR EACH ROW EXECUTE FUNCTION listing.audit_event_is_append_only();
CREATE TRIGGER audit_event_is_never_truncated BEFORE TRUNCATE ON listing.audit_event
    FOR EACH STATEMENT EXECUTE FUNCTION listing.audit_event_is_append_only();

CREATE FUNCTION listing.audit(
    p_event_id uuid, p_occurred_at timestamptz, p_source text, p_source_event_id text,
    p_action text, p_operation text, p_actor_kind text, p_actor_staff_id uuid, p_actor_subject text,
    p_actor_external text, p_actor_verified boolean, p_on_behalf_of text, p_object_type text,
    p_object_id text, p_before jsonb, p_after jsonb, p_reason text, p_applied_via_kind text,
    p_applied_via_ref text, p_result text, p_error text, p_change_id uuid
) RETURNS void
LANGUAGE plpgsql SECURITY DEFINER SET search_path = listing, pg_temp AS $$
BEGIN
    IF NOT EXISTS (SELECT FROM listing.audit_writer WHERE source = p_source AND writer_role = session_user) THEN
        RAISE EXCEPTION 'role % may not write audit source %', session_user, p_source
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    INSERT INTO listing.audit_event VALUES (
        p_event_id, p_occurred_at, p_source, p_source_event_id, p_action, p_operation, p_actor_kind, p_actor_staff_id,
        p_actor_subject, p_actor_external, p_actor_verified, p_on_behalf_of, p_object_type, p_object_id, p_before,
        p_after, p_reason, p_applied_via_kind, p_applied_via_ref, p_result, p_error, p_change_id, NULL);
END;
$$;

REVOKE ALL ON FUNCTION listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
    text, text, text, jsonb, jsonb, text, text, text, text, text, uuid) FROM PUBLIC;

-- member -------------------------------------------------------------------------------------------------------------

CREATE TABLE member.audit_writer (
    source text NOT NULL,
    writer_role text NOT NULL,
    PRIMARY KEY (source, writer_role)
);

INSERT INTO member.audit_writer (source, writer_role) VALUES
    ('member', 'foundation_member'),
    ('erasure', 'foundation_member_erase'),
    ('member_import', 'foundation_member_import');

CREATE TABLE member.audit_event (
    event_id uuid PRIMARY KEY,
    occurred_at timestamptz NOT NULL,
    source text NOT NULL,
    source_event_id text NOT NULL,
    action text NOT NULL,
    operation text NOT NULL,
    actor_kind text NOT NULL,
    actor_staff_id uuid,
    actor_subject text,
    actor_external text,
    actor_verified boolean NOT NULL,
    on_behalf_of text,
    object_type text NOT NULL,
    object_id text NOT NULL,
    before jsonb,
    after jsonb,
    reason text,
    applied_via_kind text,
    applied_via_ref text,
    result text NOT NULL,
    error text,
    change_id uuid,
    chained_at timestamptz,
    UNIQUE (source, source_event_id)
);

CREATE INDEX audit_event_unchained ON member.audit_event (occurred_at, event_id) WHERE chained_at IS NULL;

CREATE FUNCTION member.audit_event_is_append_only() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    -- The importer marks a row chained once; nothing else changes and nothing leaves.
    IF TG_OP = 'UPDATE' AND OLD.chained_at IS NULL AND NEW.chained_at IS NOT NULL
       AND (to_jsonb(NEW) - 'chained_at') = (to_jsonb(OLD) - 'chained_at') THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'an audit event is appended once and only marked chained'
        USING ERRCODE = 'insufficient_privilege';
END;
$$;

CREATE TRIGGER audit_event_is_append_only BEFORE UPDATE OR DELETE ON member.audit_event
    FOR EACH ROW EXECUTE FUNCTION member.audit_event_is_append_only();
CREATE TRIGGER audit_event_is_never_truncated BEFORE TRUNCATE ON member.audit_event
    FOR EACH STATEMENT EXECUTE FUNCTION member.audit_event_is_append_only();

CREATE FUNCTION member.audit(
    p_event_id uuid, p_occurred_at timestamptz, p_source text, p_source_event_id text,
    p_action text, p_operation text, p_actor_kind text, p_actor_staff_id uuid, p_actor_subject text,
    p_actor_external text, p_actor_verified boolean, p_on_behalf_of text, p_object_type text,
    p_object_id text, p_before jsonb, p_after jsonb, p_reason text, p_applied_via_kind text,
    p_applied_via_ref text, p_result text, p_error text, p_change_id uuid
) RETURNS void
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    IF NOT EXISTS (SELECT FROM member.audit_writer WHERE source = p_source AND writer_role = session_user) THEN
        RAISE EXCEPTION 'role % may not write audit source %', session_user, p_source
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    INSERT INTO member.audit_event VALUES (
        p_event_id, p_occurred_at, p_source, p_source_event_id, p_action, p_operation, p_actor_kind, p_actor_staff_id,
        p_actor_subject, p_actor_external, p_actor_verified, p_on_behalf_of, p_object_type, p_object_id, p_before,
        p_after, p_reason, p_applied_via_kind, p_applied_via_ref, p_result, p_error, p_change_id, NULL);
END;
$$;

REVOKE ALL ON FUNCTION member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
    text, text, text, jsonb, jsonb, text, text, text, text, text, uuid) FROM PUBLIC;

-- chain ----------------------------------------------------------------------------------------------------------------

-- Marks up to p_limit unchained rows of each service's table chained and records them; answers how many it marked and
-- how many the chain gained (a row it already holds, by (source, source_event_id), is marked and not added twice).
-- A plain row lock, not a claim: Dagster runs the importer, and a run that waits finds the rows already chained.
CREATE FUNCTION audit.chain_service_events(p_limit integer) RETURNS TABLE (taken bigint, appended bigint)
LANGUAGE sql SECURITY DEFINER SET search_path = audit, pg_temp AS $$
    WITH l AS (
        UPDATE listing.audit_event SET chained_at = now()
         WHERE event_id IN (SELECT event_id FROM listing.audit_event WHERE chained_at IS NULL
                             ORDER BY occurred_at, event_id LIMIT p_limit FOR UPDATE)
        RETURNING *),
    m AS (
        UPDATE member.audit_event SET chained_at = now()
         WHERE event_id IN (SELECT event_id FROM member.audit_event WHERE chained_at IS NULL
                             ORDER BY occurred_at, event_id LIMIT p_limit FOR UPDATE)
        RETURNING *),
    due AS (SELECT * FROM l UNION ALL SELECT * FROM m)
    SELECT count(*), count(audit.record(
        d.event_id, d.occurred_at, d.source, d.source_event_id, d.action, d.operation, d.actor_kind, d.actor_staff_id,
        d.actor_subject, d.actor_external,
        d.actor_verified AND EXISTS (SELECT FROM audit.source s WHERE s.source = d.source AND s.verifies_actor),
        d.on_behalf_of, d.object_type, d.object_id, d.before, d.after, d.reason, d.applied_via_kind, d.applied_via_ref,
        d.result, d.error, d.change_id))
    FROM due d
$$;

REVOKE ALL ON FUNCTION audit.chain_service_events(integer) FROM PUBLIC;

-- The listing service's audit events the chain already holds come home, marked chained, so its own log is whole; and a
-- rejection's reason is read from that log, at once (the chain takes it later), never from the chain.
INSERT INTO listing.audit_event
SELECT event_id, occurred_at, source, source_event_id, action, operation, actor_kind, actor_staff_id, actor_subject,
    actor_external, actor_verified, on_behalf_of, object_type, object_id, before, after, reason, applied_via_kind,
    applied_via_ref, result, error, change_id, recorded_at
FROM audit.event
WHERE object_type = 'listing' AND source IN ('listing', 'erasure');

CREATE OR REPLACE VIEW listing.rejection_reason AS
SELECT object_id AS listing_id,
    (after->>'version')::integer AS version,
    reason
FROM listing.audit_event
WHERE source = 'listing' AND object_type = 'listing' AND action = 'listing.reject';

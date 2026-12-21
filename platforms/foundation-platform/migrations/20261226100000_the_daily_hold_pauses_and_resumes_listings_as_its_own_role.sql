-- The daily standing run pauses a stopped office's or business's published listings and publishes them again when it
-- opens (foundation-listing-api hold) as a role of its own, foundation_listing_holder, never as the listing service's:
-- triggers hold it to a pause or a resume copied from the version before, and its audit events are a source of their
-- own, standing, so it cannot write one that reads as the listing service's. It acts for no caller, so it does not
-- verify an actor. Its grants are in the AWS grants (infra/aws/foundation-runtime-grants-aws.sql);
-- config/audit-events.contract.json lists the same source, its writer and its actions.

CREATE FUNCTION listing.holder_appends_only_a_pause_or_a_resume() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_listing_holder' AND NOT EXISTS (
        SELECT FROM listing.listing_version prior
         WHERE prior.listing_id = NEW.listing_id AND prior.version = NEW.version - 1
           AND ((prior.status = 'published' AND NEW.status = 'paused')
                OR (prior.status = 'paused' AND NEW.status = 'published'))
           AND prior.contract = NEW.contract
           AND prior.published_at IS NOT DISTINCT FROM NEW.published_at
           AND prior.owner_member_id IS NOT DISTINCT FROM NEW.owner_member_id
           AND prior.brokerage_id IS NOT DISTINCT FROM NEW.brokerage_id
           AND prior.business_id IS NOT DISTINCT FROM NEW.business_id
           AND prior.primary_pnu IS NOT DISTINCT FROM NEW.primary_pnu
           AND prior.place_id IS NOT DISTINCT FROM NEW.place_id
           AND prior.attributes = NEW.attributes) THEN
        RAISE EXCEPTION 'the listing hold role appends only a pause or a resume copied from the version before'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER holder_appends_only_a_pause_or_a_resume BEFORE INSERT ON listing.listing_version
    FOR EACH ROW EXECUTE FUNCTION listing.holder_appends_only_a_pause_or_a_resume();

-- Its event is the pause or the resume of the version before: that version's document, its status flipped.
CREATE FUNCTION listing.holder_emits_only_listing_versions() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    -- The version it carries is written by the same statement, which this trigger cannot see: the event is held to
    -- the version before's document (its columns and attributes; the listing API's COLUMNS).
    IF session_user = 'foundation_listing_holder' AND (NEW.type <> 'listing.version.appended.v1'
        OR NEW.payload->'listing'->>'status' IS DISTINCT FROM NEW.payload->>'status'
        OR NEW.payload->'listing'->>'listing_id' IS DISTINCT FROM NEW.payload->>'listing_id'
        OR NEW.payload->'listing'->>'version' IS DISTINCT FROM NEW.payload->>'version'
        OR NOT EXISTS (SELECT FROM listing.listing_version prior
                        WHERE prior.listing_id = (NEW.payload->>'listing_id')::uuid
                          AND prior.version = (NEW.payload->>'version')::integer - 1
                          AND prior.contract = NEW.payload->>'contract'
                          AND ((prior.status = 'published' AND NEW.payload->>'status' = 'paused')
                               OR (prior.status = 'paused' AND NEW.payload->>'status' = 'published'))
                          AND prior.published_at IS NOT DISTINCT FROM (NEW.payload->'listing'->>'published_at')::timestamptz
                          AND prior.primary_pnu IS NOT DISTINCT FROM NEW.payload->'listing'->>'primary_pnu'
                          AND prior.place_id IS NOT DISTINCT FROM NEW.payload->'listing'->>'place_id'
                          AND prior.attributes = (NEW.payload->'listing') - ARRAY['listing_id', 'status', 'version',
                              'published_at', 'updated_at', 'primary_pnu', 'place_id'])) THEN
        RAISE EXCEPTION 'the listing hold role emits only a pause or a resume of a listing version'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER holder_emits_only_listing_versions BEFORE INSERT ON listing.outbox_event
    FOR EACH ROW EXECUTE FUNCTION listing.holder_emits_only_listing_versions();

INSERT INTO listing.audit_writer (source, writer_role) VALUES ('standing', 'foundation_listing_holder');

INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES ('standing', 'foundation_listing_holder', false);

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_source_check,
    ADD CONSTRAINT event_source_check
        CHECK (source IN ('dawneer', 'audit', 'github', 'merge_queue', 'deploy', 'host_command', 'repo_settings',
                          'identity', 'aws', 'member', 'listing', 'erasure', 'member_import', 'standing')) NOT VALID;

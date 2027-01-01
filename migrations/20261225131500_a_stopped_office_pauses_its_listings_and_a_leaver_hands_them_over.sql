-- A listing may be paused: the daily standing run (foundation-listing-api hold) pauses the published listings of an
-- office or business the member service holds stopped and publishes them again when it opens (12-02 notifications
-- brief 11.4, 11.8). And an office's listing is the office's (brief 12.1): when its owner leaves, the erasure run
-- hands it over, the same status with no owner, instead of closing it.

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE listing.listing_version DROP CONSTRAINT listing_version_status_check,
    ADD CONSTRAINT listing_version_status_check
        CHECK (status IN ('draft', 'in_review', 'rejected', 'published', 'paused', 'closed')) NOT VALID;

-- The erasure role appends a closing copied from the version before, or an office listing's hand-over: the version
-- before's copy, its status kept and its owner emptied.
CREATE OR REPLACE FUNCTION listing.eraser_appends_only_a_closing() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_listing_eraser' AND NOT EXISTS (
        SELECT FROM listing.listing_version prior
         WHERE prior.listing_id = NEW.listing_id AND prior.version = NEW.version - 1
           AND prior.contract = NEW.contract
           AND prior.published_at IS NOT DISTINCT FROM NEW.published_at
           AND prior.brokerage_id IS NOT DISTINCT FROM NEW.brokerage_id
           AND prior.business_id IS NOT DISTINCT FROM NEW.business_id
           AND prior.primary_pnu IS NOT DISTINCT FROM NEW.primary_pnu
           AND prior.place_id IS NOT DISTINCT FROM NEW.place_id
           AND prior.attributes = NEW.attributes
           AND ((NEW.status = 'closed' AND prior.owner_member_id IS NOT DISTINCT FROM NEW.owner_member_id)
                OR (NEW.status = prior.status AND NEW.brokerage_id IS NOT NULL
                    AND prior.owner_member_id IS NOT NULL AND NEW.owner_member_id IS NULL))) THEN
        RAISE EXCEPTION 'the listing erasure role appends only a closing or a hand-over copied from the version before'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

-- Its event is the closing or the hand-over of the version before: the version before's document, its status closed or
-- kept (an event names no owner, so a hand-over's reads as the version before's status again).
CREATE OR REPLACE FUNCTION listing.eraser_emits_only_listing_versions() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    -- The version it carries is written by the same statement, which this trigger cannot see: the event is held to
    -- the version before's document (its columns and attributes; the listing API's COLUMNS).
    IF session_user = 'foundation_listing_eraser' AND (NEW.type <> 'listing.version.appended.v1'
        OR NEW.payload->'listing'->>'status' IS DISTINCT FROM NEW.payload->>'status'
        OR NEW.payload->'listing'->>'listing_id' IS DISTINCT FROM NEW.payload->>'listing_id'
        OR NEW.payload->'listing'->>'version' IS DISTINCT FROM NEW.payload->>'version'
        OR NOT EXISTS (SELECT FROM listing.listing_version prior
                        WHERE prior.listing_id = (NEW.payload->>'listing_id')::uuid
                          AND prior.version = (NEW.payload->>'version')::integer - 1
                          AND prior.contract = NEW.payload->>'contract'
                          AND (NEW.payload->>'status' = 'closed'
                               OR (NEW.payload->>'status' = prior.status AND prior.brokerage_id IS NOT NULL))
                          AND prior.published_at IS NOT DISTINCT FROM (NEW.payload->'listing'->>'published_at')::timestamptz
                          AND prior.primary_pnu IS NOT DISTINCT FROM NEW.payload->'listing'->>'primary_pnu'
                          AND prior.place_id IS NOT DISTINCT FROM NEW.payload->'listing'->>'place_id'
                          AND prior.attributes = (NEW.payload->'listing') - ARRAY['listing_id', 'status', 'version',
                              'published_at', 'updated_at', 'primary_pnu', 'place_id'])) THEN
        RAISE EXCEPTION 'the listing erasure role emits only a closing or a hand-over of a listing version'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

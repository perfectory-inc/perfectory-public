-- The daily standing run closes every listing of an office or business that closed for good (폐업), where it paused
-- the published ones: a closed listing starts the days its papers and it are kept for. The hold role's triggers take
-- that close beside the pause and the resume; nothing else of them changes.

CREATE OR REPLACE FUNCTION listing.holder_appends_only_a_pause_or_a_resume() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_listing_holder' AND NOT EXISTS (
        SELECT FROM listing.listing_version prior
         WHERE prior.listing_id = NEW.listing_id AND prior.version = NEW.version - 1
           AND ((prior.status = 'published' AND NEW.status = 'paused')
                OR (prior.status = 'paused' AND NEW.status = 'published')
                OR (prior.status <> 'closed' AND NEW.status = 'closed'))
           AND prior.contract = NEW.contract
           AND prior.published_at IS NOT DISTINCT FROM NEW.published_at
           AND prior.owner_member_id IS NOT DISTINCT FROM NEW.owner_member_id
           AND prior.brokerage_id IS NOT DISTINCT FROM NEW.brokerage_id
           AND prior.business_id IS NOT DISTINCT FROM NEW.business_id
           AND prior.primary_pnu IS NOT DISTINCT FROM NEW.primary_pnu
           AND prior.place_id IS NOT DISTINCT FROM NEW.place_id
           AND prior.attributes = NEW.attributes) THEN
        RAISE EXCEPTION 'the listing hold role appends only a pause, a resume or a close copied from the version before'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION listing.holder_emits_only_listing_versions() RETURNS trigger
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
                               OR (prior.status = 'paused' AND NEW.payload->>'status' = 'published')
                               OR (prior.status <> 'closed' AND NEW.payload->>'status' = 'closed'))
                          AND prior.published_at IS NOT DISTINCT FROM (NEW.payload->'listing'->>'published_at')::timestamptz
                          AND prior.primary_pnu IS NOT DISTINCT FROM NEW.payload->'listing'->>'primary_pnu'
                          AND prior.place_id IS NOT DISTINCT FROM NEW.payload->'listing'->>'place_id'
                          AND prior.attributes = (NEW.payload->'listing') - ARRAY['listing_id', 'status', 'version',
                              'published_at', 'updated_at', 'primary_pnu', 'place_id'])) THEN
        RAISE EXCEPTION 'the listing hold role emits only a pause, a resume or a close of a listing version'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

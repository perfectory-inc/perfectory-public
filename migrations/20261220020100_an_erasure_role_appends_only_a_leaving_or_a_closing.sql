-- The two erasure roles (config/privacy-retention.contract.json) may append a version, so a restore's lost leaving or a
-- leaving owner's listings are written as versions like any other. These triggers hold each to that one kind of
-- version: the member erasure role appends only a leaving (left_at set, kind and contact as the version before), the
-- listing erasure role only a closing (status closed, every other column as the version before but its times), and an
-- outbox event that carries that closing's document: the version before's, but its status, version and update time.
-- Every other role is untouched.

CREATE FUNCTION member.erase_appends_only_a_leaving() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_member_erase' AND (NEW.left_at IS NULL OR NOT EXISTS (
        SELECT FROM member.member_version prior
         WHERE prior.member_id = NEW.member_id AND prior.version = NEW.version - 1
           AND prior.kind = NEW.kind AND prior.contact_id IS NOT DISTINCT FROM NEW.contact_id)) THEN
        RAISE EXCEPTION 'the erasure role appends only a leaving copied from the version before'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER erase_appends_only_a_leaving BEFORE INSERT ON member.member_version
    FOR EACH ROW EXECUTE FUNCTION member.erase_appends_only_a_leaving();

CREATE FUNCTION listing.eraser_appends_only_a_closing() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_listing_eraser' AND (NEW.status <> 'closed' OR NOT EXISTS (
        SELECT FROM listing.listing_version prior
         WHERE prior.listing_id = NEW.listing_id AND prior.version = NEW.version - 1
           AND prior.contract = NEW.contract
           AND prior.published_at IS NOT DISTINCT FROM NEW.published_at
           AND prior.owner_member_id IS NOT DISTINCT FROM NEW.owner_member_id
           AND prior.brokerage_id IS NOT DISTINCT FROM NEW.brokerage_id
           AND prior.primary_pnu IS NOT DISTINCT FROM NEW.primary_pnu
           AND prior.place_id IS NOT DISTINCT FROM NEW.place_id
           AND prior.attributes = NEW.attributes)) THEN
        RAISE EXCEPTION 'the listing erasure role appends only a closing copied from the version before'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER eraser_appends_only_a_closing BEFORE INSERT ON listing.listing_version
    FOR EACH ROW EXECUTE FUNCTION listing.eraser_appends_only_a_closing();

CREATE FUNCTION catalog.listing_eraser_emits_only_listing_versions() RETURNS trigger
LANGUAGE plpgsql SET search_path = catalog, pg_temp AS $$
BEGIN
    -- The version it carries is written by the same statement, which this trigger cannot see: the event is held to
    -- the version before's document (its columns and attributes; the listing API's COLUMNS), closed.
    IF session_user = 'foundation_listing_eraser' AND (NEW.type <> 'listing.version.appended.v1'
        OR NEW.payload->>'status' IS DISTINCT FROM 'closed'
        OR NEW.payload->'listing'->>'status' IS DISTINCT FROM 'closed'
        OR NEW.payload->'listing'->>'listing_id' IS DISTINCT FROM NEW.payload->>'listing_id'
        OR NEW.payload->'listing'->>'version' IS DISTINCT FROM NEW.payload->>'version'
        OR NOT EXISTS (SELECT FROM listing.listing_version prior
                        WHERE prior.listing_id = (NEW.payload->>'listing_id')::uuid
                          AND prior.version = (NEW.payload->>'version')::integer - 1
                          AND prior.contract = NEW.payload->>'contract'
                          AND prior.published_at IS NOT DISTINCT FROM (NEW.payload->'listing'->>'published_at')::timestamptz
                          AND prior.primary_pnu IS NOT DISTINCT FROM NEW.payload->'listing'->>'primary_pnu'
                          AND prior.place_id IS NOT DISTINCT FROM NEW.payload->'listing'->>'place_id'
                          AND prior.attributes = (NEW.payload->'listing') - ARRAY['listing_id', 'status', 'version',
                              'published_at', 'updated_at', 'primary_pnu', 'place_id'])) THEN
        RAISE EXCEPTION 'the listing erasure role emits only a closing of a listing version'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER listing_eraser_emits_only_listing_versions BEFORE INSERT ON catalog.outbox_event
    FOR EACH ROW EXECUTE FUNCTION catalog.listing_eraser_emits_only_listing_versions();

-- The listing service writes its version events to its own outbox, listing.outbox_event, as every service writes only
-- its own schema (scale-ledger S82): the relay polls it as it polls the catalog's, and what others read of a listing
-- (the member service's view of its version events, the code server's head of the store, the lakehouse load) is in the
-- schema listing. The events already in catalog.outbox_event move with their delivery state, and the catalog keeps
-- nothing of a listing: its trigger, view, indexes and head function go.

CREATE TABLE listing.outbox_event (
    event_id uuid PRIMARY KEY,
    type text NOT NULL,
    payload jsonb NOT NULL,
    occurred_at timestamptz NOT NULL DEFAULT now(),
    published_at timestamptz,
    retry_count integer NOT NULL DEFAULT 0,
    lease_owner uuid,
    lease_until timestamptz
);

CREATE INDEX outbox_event_unpublished ON listing.outbox_event (occurred_at) WHERE published_at IS NULL;
CREATE INDEX outbox_listing_version_recent ON listing.outbox_event (occurred_at)
    WHERE type = 'listing.version.appended.v1';
CREATE INDEX outbox_listing_version_of ON listing.outbox_event ((payload->>'listing_id'), ((payload->>'version')::integer))
    WHERE type = 'listing.version.appended.v1';

INSERT INTO listing.outbox_event (event_id, type, payload, occurred_at, published_at, retry_count, lease_owner, lease_until)
SELECT event_id, type, payload, occurred_at, published_at, retry_count, lease_owner, lease_until
  FROM catalog.outbox_event WHERE type = 'listing.version.appended.v1';
DELETE FROM catalog.outbox_event WHERE type = 'listing.version.appended.v1';

-- The relay's quarantine names the outbox a row came from.
-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE catalog.outbox_quarantine DROP CONSTRAINT outbox_quarantine_source_outbox_table_check,
    ADD CONSTRAINT outbox_quarantine_source_outbox_table_check
        CHECK (source_outbox_table IN ('catalog.outbox_event', 'listing.outbox_event')) NOT VALID;

-- The listing erasure role's event is the closing of the version before, as it was in the catalog's outbox.
CREATE FUNCTION listing.eraser_emits_only_listing_versions() RETURNS trigger
LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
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

CREATE TRIGGER eraser_emits_only_listing_versions BEFORE INSERT ON listing.outbox_event
    FOR EACH ROW EXECUTE FUNCTION listing.eraser_emits_only_listing_versions();

-- The catalog's outbox carries no listing event any more, so its listing trigger has nothing to hold.
-- squawk-ignore ban-drop-trigger
DROP TRIGGER listing_eraser_emits_only_listing_versions ON catalog.outbox_event;
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.listing_eraser_emits_only_listing_versions();

-- The member service reads a listing's owner and review from these events alone, never the listing store.
CREATE VIEW listing.listing_version_event AS
SELECT event_id,
    payload->>'listing_id' AS listing_id,
    (payload->>'version')::integer AS version,
    payload->>'status' AS status,
    (payload->>'owner_member_id')::uuid AS owner_member_id,
    occurred_at
FROM listing.outbox_event
WHERE type = 'listing.version.appended.v1';

-- Its one reader, the member service, reads listing.listing_version_event from this release.
-- squawk-ignore ban-drop-view
DROP VIEW catalog.listing_version_event;
DROP INDEX catalog.outbox_listing_version_recent;
DROP INDEX catalog.outbox_listing_version_of;

-- The store's head for the code server's observer: how many version events and the newest one's time.
CREATE FUNCTION listing.listing_version_head() RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = listing, pg_temp AS $$
    SELECT count(*) || ':' || coalesce(max(occurred_at)::text, '')
    FROM listing.outbox_event
    WHERE type = 'listing.version.appended.v1'
$$;

REVOKE ALL ON FUNCTION listing.listing_version_head() FROM PUBLIC;
-- Its one caller, the code server's observer, calls listing.listing_version_head from this release.
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.listing_version_head();

-- A listing past its period leaves with its events, now in its own outbox.
CREATE OR REPLACE FUNCTION listing.listings_past_retention(keep_days integer) RETURNS SETOF uuid
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    gone uuid[];
BEGIN
    -- No write appends a version between the choice and the delete: a listing reopened then would lose it.
    LOCK TABLE listing.listing_version IN SHARE ROW EXCLUSIVE MODE;
    gone := listing.listing_ids_past_retention(keep_days);
    DELETE FROM listing.outbox_event
     WHERE type = 'listing.version.appended.v1' AND (payload->>'listing_id')::uuid = ANY (gone);
    DELETE FROM listing.listing_version WHERE listing_id = ANY (gone);
    RETURN QUERY SELECT unnest(gone);
END;
$$;

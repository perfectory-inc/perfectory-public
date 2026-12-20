-- A listing whose newest version is closed is kept for its period from that closing
-- (config/privacy-retention.contract.json listing_advertisement), then leaves whole: its photos, every version, and
-- every outbox event that carries one (the lakehouse copy follows: the listing version load forgets a version whose
-- event is gone). The listing erasure role calls these two functions and holds no DELETE: the erasure run first reads
-- the photo keys and deletes them from the photo store and its copy, then deletes the listings, so a run that fails
-- between leaves the listings for the next one to finish.

-- The listings past their period.
CREATE FUNCTION listing.listing_ids_past_retention(keep_days integer) RETURNS uuid[]
LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
BEGIN
    IF keep_days IS NULL OR keep_days < 1 THEN
        RAISE EXCEPTION 'a retention is a positive number of days' USING ERRCODE = 'invalid_parameter_value';
    END IF;
    RETURN (SELECT coalesce(array_agg(listing_id ORDER BY listing_id), '{}')
              FROM listing.listing_current
             WHERE status = 'closed' AND recorded_at < now() - make_interval(days => keep_days));
END;
$$;

-- The photo keys only the listings past their period name, sorted: a photo is stored once under its bytes' hash, so a
-- listing that stays may name the same key.
CREATE FUNCTION listing.photos_past_retention(keep_days integer) RETURNS text[]
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
    WITH gone AS (SELECT unnest(listing.listing_ids_past_retention(keep_days)) AS listing_id)
    SELECT coalesce(array_agg(DISTINCT photo ORDER BY photo), '{}')
      FROM listing.listing_version v
      JOIN gone USING (listing_id),
           jsonb_array_elements_text(coalesce(v.attributes->'photos', '[]')) AS photo
     WHERE NOT EXISTS (SELECT FROM listing.listing_version kept
                        WHERE kept.listing_id NOT IN (SELECT listing_id FROM gone)
                          AND kept.attributes->'photos' ? photo);
$$;

-- Deletes the listings past their period with their outbox events; answers their ids.
CREATE FUNCTION listing.listings_past_retention(keep_days integer) RETURNS SETOF uuid
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, catalog, pg_temp AS $$
DECLARE
    gone uuid[];
BEGIN
    -- No write appends a version between the choice and the delete: a listing reopened then would lose it.
    LOCK TABLE listing.listing_version IN SHARE ROW EXCLUSIVE MODE;
    gone := listing.listing_ids_past_retention(keep_days);
    DELETE FROM catalog.outbox_event
     WHERE type = 'listing.version.appended.v1' AND (payload->>'listing_id')::uuid = ANY (gone);
    DELETE FROM listing.listing_version WHERE listing_id = ANY (gone);
    RETURN QUERY SELECT unnest(gone);
END;
$$;

REVOKE ALL ON FUNCTION listing.listing_ids_past_retention(integer) FROM PUBLIC;
REVOKE ALL ON FUNCTION listing.photos_past_retention(integer) FROM PUBLIC;
REVOKE ALL ON FUNCTION listing.listings_past_retention(integer) FROM PUBLIC;

-- A listing that is not out leaves once no one has written it for its period: one that closed, and one its lister left
-- half-written, never out or closed and being put out again. One that waits for a reviewer is staff's to answer, and stays.
CREATE OR REPLACE FUNCTION listing.listing_ids_past_retention(keep_days integer) RETURNS uuid[]
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
BEGIN
    IF keep_days IS NULL OR keep_days < 1 THEN
        RAISE EXCEPTION 'a retention is a positive number of days' USING ERRCODE = 'invalid_parameter_value';
    END IF;
    RETURN (SELECT coalesce(array_agg(listing_id ORDER BY listing_id), '{}')
              FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version)
             WHERE l.publication <> 'published' AND l.revision <> 'in_review'
               AND v.recorded_at < now() - make_interval(days => keep_days));
END;
$$;

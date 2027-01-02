-- A photo's file is kept by the rows that name it: an upload its member may still put in a listing, and a listing's
-- versions. What lets such a row go writes its photo here in the same transaction; the erasure run deletes the files of
-- those no row names any more, then their rows here. A run that stops halfway leaves the rest to the next.
SET LOCAL lock_timeout = '10s';

CREATE TABLE listing.photo_leaving (photo text PRIMARY KEY);

-- The photos whose files the run deletes. No upload comes to one of them until its file and its row there are gone, so
-- no listing names a file that is about to go.
CREATE VIEW listing.photo_to_delete AS
SELECT photo
  FROM listing.photo_leaving AS leaving
 WHERE NOT EXISTS (SELECT FROM listing.photo_upload AS kept WHERE kept.photo = leaving.photo)
   AND NOT EXISTS (SELECT FROM listing.listing_version AS kept, jsonb_array_elements_text(kept.body->'photos') AS named (photo)
                    WHERE named.photo = leaving.photo);

-- Lets go the uploads of `leaving`, anyone's that came to no photo in its day, and anyone's `unnamed_days` old: a
-- listing's versions keep the photos they name.
CREATE FUNCTION listing.photo_uploads_let_go(leaving uuid[], unnamed_days integer) RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    gone bigint;
BEGIN
    -- What a listing is being written with, or an upload is coming to, is written before this or after all of it.
    LOCK TABLE listing.photo_upload IN EXCLUSIVE MODE;
    WITH ended AS (
        DELETE FROM listing.photo_upload
         WHERE member_id = ANY (leaving)
            OR asked_at < now() - CASE WHEN photo IS NULL THEN interval '24 hours'
                                       ELSE make_interval(days => unnamed_days) END
        RETURNING photo
    ), told AS (
        INSERT INTO listing.photo_leaving
        SELECT DISTINCT photo FROM ended
         WHERE photo IS NOT NULL
           AND NOT EXISTS (SELECT FROM listing.listing_version AS kept, jsonb_array_elements_text(kept.body->'photos') AS named (photo)
                            WHERE named.photo = ended.photo)
        ON CONFLICT DO NOTHING
    )
    SELECT count(*) INTO gone FROM ended;
    RETURN gone;
END;
$$;
REVOKE ALL ON FUNCTION listing.photo_uploads_let_go(uuid[], integer) FROM PUBLIC;

CREATE OR REPLACE FUNCTION listing.listings_past_retention(keep_days integer) RETURNS SETOF uuid
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    gone uuid[];
BEGIN
    -- No write appends a version between the choice and the delete: a listing reopened then would lose it. Nor does an
    -- upload come to a photo that leaves here.
    LOCK TABLE listing.listing, listing.listing_version, listing.photo_upload IN SHARE ROW EXCLUSIVE MODE;
    gone := listing.listing_ids_past_retention(keep_days);
    INSERT INTO listing.photo_leaving
    SELECT DISTINCT named.photo
      FROM listing.listing_version AS leaves, jsonb_array_elements_text(leaves.body->'photos') AS named (photo)
     WHERE leaves.listing_id = ANY (gone)
    ON CONFLICT DO NOTHING;
    DELETE FROM listing.listing WHERE listing_id = ANY (gone);
    DELETE FROM listing.listing_version WHERE listing_id = ANY (gone);
    RETURN QUERY SELECT unnest(gone);
END;
$$;

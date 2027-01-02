-- A photo a member uploaded and no listing names is theirs alone: its file is named here for the erasure run to delete
-- once they are erased (erase-owner --photos). The same bytes are one file, so another member's upload of them keeps it.
SET LOCAL lock_timeout = '10s';

CREATE FUNCTION listing.photos_of_no_listing(leaving uuid[]) RETURNS text[]
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
    SELECT coalesce(array_agg(DISTINCT photo ORDER BY photo), '{}')
      FROM listing.photo_upload theirs
     WHERE member_id = ANY (leaving) AND photo IS NOT NULL
       AND NOT EXISTS (SELECT FROM listing.photo_upload other
                        WHERE other.photo = theirs.photo AND other.member_id <> ALL (leaving))
       AND NOT EXISTS (SELECT FROM listing.listing_version kept, jsonb_array_elements_text(kept.body->'photos') AS named (photo)
                        WHERE named.photo = theirs.photo);
$$;
REVOKE ALL ON FUNCTION listing.photos_of_no_listing(uuid[]) FROM PUBLIC;

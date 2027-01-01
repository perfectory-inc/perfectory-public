-- Who a listing's versions say was put in charge of it last, though they may have left since, and when it was last given
-- to them by another. One that lost whoever was is its organization's alone, which is no giving.
CREATE VIEW listing.put_in_charge AS
SELECT listing_id, (array_agg(owner_member_id ORDER BY version DESC))[1] AS member_id,
       max(recorded_at) FILTER (WHERE version > first AND owner_member_id IS NOT NULL
                                  AND owner_member_id IS DISTINCT FROM before) AS given_at
  FROM (SELECT listing_id, version, recorded_at, owner_member_id,
               lag(owner_member_id) OVER (PARTITION BY listing_id ORDER BY version) AS before,
               min(version) OVER (PARTITION BY listing_id) AS first
          FROM listing.listing_version) v
 GROUP BY listing_id;

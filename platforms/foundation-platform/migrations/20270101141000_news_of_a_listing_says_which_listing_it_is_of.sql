-- The end of an address, which tells one listing from another in a line: the dong or the ri, and the lot number.
CREATE FUNCTION listing.address_end(address text) RETURNS text LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN substring(address FROM '[^ ]+(?: 산)? [^ ]+$');
-- The address is the standing land's. A version of another land goes without it, and a report's news is of the version
-- that was reported: its reporter hears of no land they did not see.
CREATE OR REPLACE VIEW listing.review_news AS
    SELECT v.listing_id, v.version, v.written_tx, v.recorded_at, v.owner_member_id, v.organization_id, v.revision = 'none' AS approved,
           v.body->>'visibility' AS visibility, v.publication = 'published' AS still_shown,
           v.body->>'category' AS category,
           CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address
      FROM listing.listing_version v
      JOIN listing.listing_version prior ON prior.listing_id = v.listing_id AND prior.version = v.version - 1
      JOIN listing.listing l ON l.listing_id = v.listing_id
     WHERE prior.revision = 'in_review' AND (v.revision = 'rejected' OR (v.publication = 'published' AND v.revision = 'none'));
CREATE OR REPLACE VIEW listing.report_news AS
    SELECT r.report_id, r.listing_id, r.reporter_member_id, r.owner_member_id, r.organization_id, r.reason,
           d.decision, d.restrict_until, d.listing_closed, d.written_tx, d.decided_at,
           v.body->>'category' AS category,
           CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
      LEFT JOIN listing.listing_version v ON v.listing_id = r.listing_id AND v.version = r.listing_version
      LEFT JOIN listing.listing l ON l.listing_id = r.listing_id;

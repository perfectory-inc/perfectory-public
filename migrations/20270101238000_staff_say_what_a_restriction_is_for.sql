-- Who may not list for a while reads why from the staff who decided it, not from the report, which may be wrong.
SET LOCAL lock_timeout = '10s';

-- Codes of the listing contract's x-listing.report.reasons. A restriction from before staff said them has none, and is for
-- what its report said.
ALTER TABLE listing.listing_report_decision
    ADD COLUMN reasons text[],
    ADD CONSTRAINT listing_report_decision_only_a_restriction_says_reasons
        CHECK (reasons IS NULL OR (decision = 'restrict' AND cardinality(reasons) > 0)) NOT VALID;

CREATE OR REPLACE VIEW listing.posting_restriction AS
    SELECT r.owner_member_id, r.organization_id, d.restrict_until AS until, d.report_id,
           coalesce(d.reasons, ARRAY[r.reason]) AS reasons
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
     WHERE d.restrict_until IS NOT NULL
       AND NOT EXISTS (SELECT FROM listing.listing_report_undone u WHERE u.report_id = d.report_id);

CREATE OR REPLACE VIEW listing.report_news AS
    SELECT r.report_id, r.listing_id, r.reporter_member_id, r.owner_member_id, r.organization_id, r.reason,
           d.decision, d.restrict_until, d.listing_closed, d.written_tx, d.decided_at,
           v.body->>'category' AS category,
           CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address,
           coalesce(d.reasons, ARRAY[r.reason]) AS reasons
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
      LEFT JOIN listing.listing_version v ON v.listing_id = r.listing_id AND v.version = r.listing_version
      LEFT JOIN listing.listing l ON l.listing_id = r.listing_id;

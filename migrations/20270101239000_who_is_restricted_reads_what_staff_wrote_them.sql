-- A restriction for `other` says nothing its lister could put right: staff write them why, and they read it as it was
-- written. It is kept as why staff took a listing down is, in the reason of the decision's audit event.
SET LOCAL lock_timeout = '10s';

CREATE INDEX audit_event_of_a_reports_decision ON listing.audit_event (object_id) WHERE action = 'listing_report.decide';

CREATE VIEW listing.restriction_reason AS
SELECT object_id AS report_id, reason AS told
  FROM listing.audit_event
 WHERE source = 'listing' AND object_type = 'listing_report' AND action = 'listing_report.decide' AND after ? 'told_lister';

CREATE OR REPLACE VIEW listing.posting_restriction AS
    SELECT r.owner_member_id, r.organization_id, d.restrict_until AS until, d.report_id,
           coalesce(d.reasons, ARRAY[r.reason]) AS reasons, t.told
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
      LEFT JOIN listing.restriction_reason t ON t.report_id = d.report_id::text
     WHERE d.restrict_until IS NOT NULL
       AND NOT EXISTS (SELECT FROM listing.listing_report_undone u WHERE u.report_id = d.report_id);

CREATE OR REPLACE VIEW listing.report_news AS
    SELECT r.report_id, r.listing_id, r.reporter_member_id, r.owner_member_id, r.organization_id, r.reason,
           d.decision, d.restrict_until, d.listing_closed, d.written_tx, d.decided_at,
           v.body->>'category' AS category,
           CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address,
           coalesce(d.reasons, ARRAY[r.reason]) AS reasons, t.told
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
      LEFT JOIN listing.listing_version v ON v.listing_id = r.listing_id AND v.version = r.listing_version
      LEFT JOIN listing.listing l ON l.listing_id = r.listing_id
      LEFT JOIN listing.restriction_reason t ON t.report_id = d.report_id::text;

-- The new service may start before the grants are given again.
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_listing') THEN
        GRANT SELECT ON listing.restriction_reason TO foundation_listing;
    END IF;
END
$$;

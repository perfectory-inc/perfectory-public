-- A restriction holds the business a reported listing was listed by too (직거래): a business may have more than one
-- representative, and one restricted 대표 must not list again through another. The report keeps who listed it, as it
-- keeps the office.
ALTER TABLE listing.listing_report ADD COLUMN business_id uuid;

-- The reports so far, from the version each reporter saw.
UPDATE listing.listing_report AS r
SET business_id = v.business_id
FROM listing.listing_version AS v
WHERE v.listing_id = r.listing_id AND v.version = r.listing_version AND v.business_id IS NOT NULL;

-- Who may not list or submit, until when: a restrict decision holds the owner, and the office or the business its
-- listing named.
CREATE OR REPLACE VIEW listing.posting_restriction AS
SELECT r.owner_member_id, r.brokerage_id, d.restrict_until AS until, d.report_id, r.business_id
FROM listing.listing_report AS r
JOIN listing.listing_report_decision AS d USING (report_id)
WHERE d.restrict_until IS NOT NULL;

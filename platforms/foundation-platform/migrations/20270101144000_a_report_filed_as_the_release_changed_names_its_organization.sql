-- The release before last filed reports beside its successor for a few minutes, under columns no one reads any more.
UPDATE listing.listing_report SET organization_id = coalesce(brokerage_id, business_id)
 WHERE organization_id IS NULL AND coalesce(brokerage_id, business_id) IS NOT NULL;

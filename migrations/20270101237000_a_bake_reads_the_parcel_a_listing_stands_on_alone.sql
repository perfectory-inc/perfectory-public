-- The parcel each listing out or under review stands on: the by-parcel bake compares it with the bundle it is about to
-- serve (check-parcel-numbers) and needs nothing else of a listing.
CREATE VIEW listing.parcel_number AS
SELECT listing_id, body #>> '{parcels,0,pnu}' AS pnu
FROM listing.listing
WHERE (publication = 'published' OR revision = 'in_review') AND body #>> '{parcels,0,pnu}' IS NOT NULL;

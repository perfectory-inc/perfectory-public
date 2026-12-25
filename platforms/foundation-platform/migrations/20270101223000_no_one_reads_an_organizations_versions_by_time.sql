-- The address that listed an organization's versions by time is gone, and it alone read them so. The versions stay.
SET LOCAL lock_timeout = '10s';
DROP INDEX listing.listing_version_organization_activity;

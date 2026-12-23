-- The decision event has carried it since the first; the member service's inbox keeps it, so an owner hears that their
-- listing was taken down only when it was. Decisions delivered before stay empty: their owners were told.
ALTER TABLE member.listing_report_event ADD COLUMN listing_closed boolean;

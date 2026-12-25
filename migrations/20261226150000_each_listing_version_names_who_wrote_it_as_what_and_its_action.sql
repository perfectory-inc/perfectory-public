-- Each listing version names who wrote it (the member; none for staff and the system), as what (their part in the
-- office or business, staff or the system) and the lifecycle action, so an office's representative reads its listings'
-- writes without the service reading the audit table. Versions written before stay empty (pre-launch).
ALTER TABLE listing.listing_version
    ADD COLUMN written_by uuid,
    ADD COLUMN written_as text
        CHECK (written_as IN ('representative', 'broker', 'assistant', 'business', 'staff', 'system')),
    ADD COLUMN action text;

CREATE INDEX listing_version_office_activity
    ON listing.listing_version (brokerage_id, recorded_at DESC, listing_id, version DESC)
    WHERE brokerage_id IS NOT NULL;

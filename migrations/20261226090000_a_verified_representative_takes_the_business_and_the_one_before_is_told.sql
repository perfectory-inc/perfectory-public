-- A business is one person's in the first version (owner 2026-12-02): a member the tax office confirms as its 대표
-- (number, opening date and the verified name all match) takes it over, and whoever held it is let go and told
-- (business_taken_over, about the business by its id). A widening, not a contract step: every row the old checks
-- accepted, these accept.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.notification DROP CONSTRAINT notification_kind_check,
    ADD CONSTRAINT notification_kind_check
        CHECK (kind IN ('listing_approved', 'listing_rejected', 'listing_bookmarked', 'listing_report_decided',
                        'listing_taken_down', 'listing_warned', 'posting_restricted', 'business_taken_over')) NOT VALID,
    DROP CONSTRAINT notification_target_kind_check,
    ADD CONSTRAINT notification_target_kind_check
        CHECK (target_kind IN ('listing', 'parcel', 'court_auction', 'manufacturer', 'industrial_complex', 'business'))
        NOT VALID;
ALTER TABLE member.notification VALIDATE CONSTRAINT notification_kind_check;
ALTER TABLE member.notification VALIDATE CONSTRAINT notification_target_kind_check;

-- A member joins an office by proving themselves against the broker roster (the sign-up slice): the
-- membership version keeps where the proof came from and, when the roster answered, which roster row it was. The
-- roster is append-only, so `catalog.real_estate_broker_member.id` names that row for good; no foreign key, because
-- the member schema's role reads the roster and nothing else writes across the two.
ALTER TABLE member.brokerage_membership_version
    ADD COLUMN verified_by text CHECK (verified_by IN ('registry', 'vworld_live')),
    ADD COLUMN verified_roster_member_id bigint CHECK (verified_roster_member_id IS NULL OR verified_by = 'registry');

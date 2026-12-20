-- A roster office carries what a business's claim is compared against: its representative, phone
-- and the two addresses as the register writes them, and the place the roster load resolved them
-- to (the 지번 address, else the road address, through the one place-identity resolver, then the
-- place-id bridge), with its 동·층·호 in the one comparable form. An office the resolver cannot
-- place is still a roster row: it has no place id and says why.
-- The rows loaded before this carry none; the load's new code version reloads every office.
ALTER TABLE member.real_estate_broker_office
    ADD COLUMN representative_name text,
    ADD COLUMN phone_number text,
    ADD COLUMN jibun_address text,
    ADD COLUMN road_address text,
    ADD COLUMN pnu text CHECK (pnu ~ '^[0-9]{19}$'),
    ADD COLUMN place_id text CHECK (length(btrim(place_id)) > 0),
    -- `unit_key`'s form: `101동 2층 201호`, the parts it found.
    ADD COLUMN address_unit text CHECK (length(btrim(address_unit)) > 0),
    -- Why the office has no place id; null on an office the load placed and on a row loaded before it.
    ADD COLUMN place_unresolved_reason text CHECK (place_id IS NULL OR place_unresolved_reason IS NULL);

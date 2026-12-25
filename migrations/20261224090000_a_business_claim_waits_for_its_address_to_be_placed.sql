-- A business claim the tax office confirmed (config/member.contract.json BusinessClaim: its number, opening date, 대표,
-- trade name and address all matched, valid 01) waits for its address to be placed before its member joins
-- (x-member.broker_office): a broker office's business is refused. Three append-only tables, each written by one role:
--
-- - business_claim, the member service's: the claim as the tax office confirmed it, the business's facts kept (the
--   대표's name never: only which roster offices' 대표 it matched, named_offices, as `sigungu_code:registration_no`).
-- - business_claim_place, the lane business_claim_place's (the runtime role): the place the one resolver gave its
--   address, or why it gave none, as the roster load places an office.
-- - business_claim_decision, the member service's: what the claim came to, once.
--
-- The erasure run deletes a leaving member's claims with their place and decision (member_activity).

CREATE TABLE member.business_claim (
    claim_id uuid PRIMARY KEY,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    business_no text NOT NULL CHECK (business_no ~ '^[0-9]{10}$'),
    start_date date NOT NULL,
    trade_name text NOT NULL CHECK (length(btrim(trade_name)) BETWEEN 1 AND 200),
    address text NOT NULL CHECK (length(btrim(address)) BETWEEN 1 AND 300),
    -- catalog_domain unit_key's form (`101동 2층 201호`), none when the address names no unit.
    address_unit text CHECK (length(btrim(address_unit)) > 0),
    named_offices text[] NOT NULL DEFAULT '{}',
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX business_claim_member ON member.business_claim (member_id);
CREATE INDEX business_claim_business ON member.business_claim (business_no);

CREATE TABLE member.business_claim_place (
    claim_id uuid PRIMARY KEY REFERENCES member.business_claim (claim_id),
    pnu text CHECK (pnu ~ '^[0-9]{19}$'),
    place_id text CHECK (length(btrim(place_id)) > 0),
    place_unresolved_reason text,
    placed_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT a_place_or_why_not CHECK ((place_id IS NULL) <> (place_unresolved_reason IS NULL))
);

CREATE TABLE member.business_claim_decision (
    claim_id uuid PRIMARY KEY REFERENCES member.business_claim (claim_id),
    outcome text NOT NULL CHECK (outcome IN ('joined', 'broker_office', 'represented', 'address_unchecked')),
    -- The roster office a broker office's claim matched, and by what.
    office_sigungu_code text,
    office_registration_no text,
    matched_by text CHECK (matched_by IN ('trade_name', 'representative')),
    decided_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT a_broker_office_names_its_office CHECK (
        (outcome = 'broker_office') = (office_sigungu_code IS NOT NULL AND office_registration_no IS NOT NULL
                                       AND matched_by IS NOT NULL))
);

-- The place lane's reader asks which claims wait for a place; the decision asks which placed claims wait for one.
CREATE INDEX business_claim_recorded ON member.business_claim (recorded_at);

-- The claims' head for the code server's observer (contract collect.observed_sources business_claims): how many claims
-- and the newest one's time. A new claim moves it, and the roster lane, which places the waiting claims, starts.
CREATE FUNCTION member.business_claim_head() RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = member, pg_temp AS $$
    SELECT count(*) || ':' || coalesce(max(recorded_at)::text, '') FROM member.business_claim
$$;

REVOKE ALL ON FUNCTION member.business_claim_head() FROM PUBLIC;

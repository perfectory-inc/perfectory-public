-- A listing is the versions it was published in, its fields declared once in a contract (root ADR-0658).
--
-- Listing fields will be redesigned again, so no field is a column here. The contract
-- `config/listing.contract.json` declares them; the service validates every write with it and stores
-- them as the contract's shape in `attributes`, under the contract's id (`contract`) so a version reads by the
-- contract it was written under after the fields evolve. The columns are the few no redesign touches: the ids,
-- the life stage, the version, its times, the owner's and the brokerage's ids in the members domain,
-- and the parcel and place the listing stands on. Adding a field changes the contract only.
--
-- A version is never rewritten or removed: a change is the next version (append-only, the runtime role
-- holds SELECT and INSERT only, infra/compose/grant-foundation-runtime.sql), written with its outbox event
-- `listing.version.appended.v1` in the same statement, which carries the whole version to the lakehouse's
-- history (this table is the write record, the lakehouse the history and analysis record). The newest version
-- is the one its owner edits (`listing.listing_current`); the public sees the newest published or closed
-- version when it is published, so a revision under review never hides the published one. No person is in a
-- row: names and phones live in the members-and-customers domain (root ADR-0655 domain 3), which a row names by
-- id; no official fact is either: a listing names its place by place_id and joins the official values.
CREATE SCHEMA IF NOT EXISTS listing;

CREATE TABLE listing.listing_version (
    listing_id uuid NOT NULL,
    version integer NOT NULL CHECK (version >= 1),
    status text NOT NULL CHECK (status IN ('draft', 'in_review', 'rejected', 'published', 'closed')),
    published_at timestamptz,
    updated_at timestamptz NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    owner_member_id uuid,
    brokerage_id uuid,
    primary_pnu text CHECK (primary_pnu ~ '^[0-9]{19}$'),
    place_id text,
    contract text NOT NULL,
    attributes jsonb NOT NULL CHECK (jsonb_typeof(attributes) = 'object'),
    PRIMARY KEY (listing_id, version)
);

CREATE VIEW listing.listing_current AS
SELECT DISTINCT ON (listing_id) *
FROM listing.listing_version
ORDER BY listing_id, version DESC;

-- An owner's listing passes to the platform's brokerage when they sign a contract with it, and comes back when that ends.
-- Whose it is, is the listing's own (organization_id, owner_member_id); under which contract, is written here.

-- The day it is, where the listings are: what ends or begins with a day is read against this alone.
CREATE FUNCTION listing.today() RETURNS date LANGUAGE sql STABLE PARALLEL SAFE
    RETURN (now() AT TIME ZONE 'Asia/Seoul')::date;

-- A contract as its agent wrote it down: only added to. Written again (a longer one), the newest holds.
CREATE TABLE listing.entrustment (
    listing_id uuid NOT NULL,
    -- The version of the listing that wrote it, the brokerage's.
    version integer NOT NULL,
    -- The owner's last version before it was the brokerage's: whom it goes back to, and what a review had checked. Null
    -- of one the brokerage listed itself for an owner who never did: it ends with its contract.
    from_version integer,
    -- The member service's request to sell it; none once that is erased with its member.
    request_id uuid REFERENCES member.deal_request (request_id) ON DELETE SET NULL,
    starts_on date NOT NULL,
    ends_on date NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (listing_id, version),
    CONSTRAINT of_a_version FOREIGN KEY (listing_id, version) REFERENCES listing.listing_version (listing_id, version) ON DELETE CASCADE,
    CONSTRAINT it_ends_after_it_starts CHECK (starts_on <= ends_on),
    CONSTRAINT it_was_the_owners_before CHECK (from_version < version)
);
CREATE INDEX entrustment_of_a_request ON listing.entrustment (request_id);

-- The one contract a listing is under: its newest, while the brokerage that wrote it has the listing.
CREATE VIEW listing.entrusted AS
SELECT e.listing_id, e.version, e.from_version, e.request_id, e.starts_on, e.ends_on, l.organization_id,
       -- One the brokerage took off the market for now goes back too; one it sold stays.
       l.publication = 'closed' AND l.closed_reason <> 'withdrawn' AS ended
  FROM listing.entrustment e
  JOIN listing.listing_version v USING (listing_id, version)
  JOIN listing.listing l ON l.listing_id = e.listing_id AND l.organization_id = v.organization_id
 WHERE NOT EXISTS (SELECT FROM listing.entrustment later WHERE later.listing_id = e.listing_id AND later.version > e.version);

-- The last day the brokerage may show the listing, its contract's; null of one under none. Past it the listing is shown
-- no more until the daily run gives it back. On the row, for every question about what is out asks it: contracts that
-- ended long ago are not read again. Written with the contract, and gone once another has the listing (store::commit_in).
ALTER TABLE listing.listing ADD COLUMN contract_ends_on date;

-- Who had a listing before the brokerage has it, and reads what it does with it: who answered for it, while they are of
-- their business, and its representatives. They change nothing: visible::held_by has no part of this.
CREATE VIEW listing.entrusted_by AS
SELECT e.listing_id, m.member_id
  FROM listing.entrusted e
  JOIN listing.listing_version was ON was.listing_id = e.listing_id AND was.version = e.from_version
  JOIN member.membership_current m ON m.organization_id = was.organization_id
 WHERE m.role = 'representative' OR m.member_id = was.owner_member_id;

-- The requests to sell a listing that its member may sign a contract for now, and with whom.
CREATE VIEW member.may_entrust AS
SELECT r.request_id, r.listing_id, r.member_id, b.organization_id
  FROM member.deal_request r
  JOIN member.acting_member USING (member_id)
 CROSS JOIN member.deal_brokerage b
 WHERE r.side = 'sell' AND r.status <> 'ended' AND r.listing_id IS NOT NULL
   AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id);

-- News for the owner: the listing is the brokerage's now, or theirs again. A contract written again, and the end of one
-- the brokerage listed itself, move nothing.
CREATE VIEW listing.entrust_news AS
SELECT v.listing_id, v.version, v.written_tx, v.recorded_at, v.action = 'release' AS given_back,
       CASE v.action WHEN 'release' THEN v.organization_id ELSE prior.organization_id END AS organization_id,
       CASE v.action WHEN 'release' THEN v.owner_member_id ELSE prior.owner_member_id END AS owner_member_id,
       v.publication = 'published' AS shown, v.revision = 'in_review' AS in_review, v.body->>'category' AS category,
       CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address
  FROM listing.listing_version v
  JOIN listing.listing_version prior ON prior.listing_id = v.listing_id AND prior.version = v.version - 1
  JOIN listing.listing l ON l.listing_id = v.listing_id
 WHERE v.action IN ('entrust', 'release') AND v.organization_id IS DISTINCT FROM prior.organization_id;

-- What is told of the listings that are out is told of none whose contract is over.
CREATE OR REPLACE VIEW listing.offer AS
SELECT l.listing_id,
       CASE WHEN l.organization_id = b.organization_id THEN 'platform_brokerage' ELSE 'direct' END AS handled_by,
       l.visibility, l.pnu, l.address, l.filterable->>'category' AS category, l.filterable->>'deal_type' AS deal_type,
       l.price_krw, l.area_m2, l.floor_area_m2,
       -- The edge serves the photos of a public listing alone.
       CASE WHEN l.visibility = 'public' THEN l.body #>> '{photos,0}' END AS photo,
       (SELECT coalesce(jsonb_agg(hoist ORDER BY hoist.capacity_ton DESC NULLS LAST, hoist.lifting_type), '[]')
          FROM (SELECT one->>'lifting_type' AS lifting_type, (one->>'capacity_ton')::float8 AS capacity_ton, count(*) AS count
                  FROM jsonb_path_query(l.body, '$.spaces[*].facilities.hoist_cranes[*]') one GROUP BY 1, 2) hoist) AS hoists,
       (SELECT count(*) FROM listing.listing n
         WHERE n.body->'parcels' @> jsonb_build_array(jsonb_build_object('place_id', l.place_id))
           AND n.listing_id <> l.listing_id AND n.publication = 'published'
           AND (n.visibility = 'public' OR n.organization_id = b.organization_id
                OR (n.organization_kind = 'business' AND n.visibility = 'verified_business'))
           AND CASE WHEN n.organization_id IS NOT NULL
                    THEN EXISTS (SELECT FROM member.organization_open p WHERE p.organization_id = n.organization_id)
                    ELSE n.owner_member_id IS NULL
                         OR EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = n.owner_member_id) END) AS others_on_parcel
  FROM listing.listing l
  JOIN member.organization_open o USING (organization_id)
 CROSS JOIN member.deal_brokerage b
 WHERE l.publication = 'published'
   AND (l.organization_id = b.organization_id
        OR (l.organization_kind = 'business' AND l.visibility IN ('public', 'verified_business')))
   AND (l.contract_ends_on IS NULL OR l.contract_ends_on >= listing.today());

CREATE OR REPLACE VIEW listing.contactable AS
SELECT l.listing_id, m.member_id, l.organization_id AS holder_organization_id,
       CASE WHEN l.organization_id IS NULL THEN l.owner_member_id END AS holder_member_id
  FROM listing.listing l CROSS JOIN member.acting_member m
 WHERE l.publication = 'published'
   AND CASE WHEN l.organization_id IS NOT NULL
            THEN EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = l.organization_id)
            ELSE EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = l.owner_member_id) END
   AND (l.visibility = 'public'
        OR (l.visibility = 'verified_business'
            AND EXISTS (SELECT FROM member.membership_current b WHERE b.kind = 'business' AND b.member_id = m.member_id))
        OR EXISTS (SELECT FROM member.membership_current h
                    WHERE h.organization_id = l.organization_id AND h.member_id = m.member_id)
        OR (l.organization_id IS NULL AND l.owner_member_id = m.member_id)
        OR EXISTS (SELECT FROM member.shown_listing s WHERE s.listing_id = l.listing_id AND s.member_id = m.member_id))
   AND (l.contract_ends_on IS NULL OR l.contract_ends_on >= listing.today());

CREATE OR REPLACE VIEW listing.spoken_of AS
SELECT listing_id, filterable->>'category' AS category, address, publication = 'published' AND NOT over AS published,
       -- The edge serves the photos of a public listing alone.
       CASE WHEN publication = 'published' AND NOT over AND visibility = 'public' THEN body #>> '{photos,0}' END AS photo
  FROM listing.listing l
 CROSS JOIN LATERAL (SELECT coalesce(l.contract_ends_on < listing.today(), false) AS over) contract;

-- The version a listing is at too: its agent names it to write a contract down.
CREATE OR REPLACE VIEW listing.listing_of AS
    SELECT l.listing_id, member.in_charge(l.organization_id, l.owner_member_id) AS owner_member_id, l.organization_id,
           l.organization_kind, v.body #>> '{parcels,0,place_id}' AS place_id,
           CASE WHEN l.publication = 'closed' AND l.revision = 'none' THEN v.recorded_at END AS closed_at, l.version
      FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version);

-- The erasure and the standing run write only what is theirs, one rule for both roles. The erasure run ends an old
-- listing of no organization with the fields it stood with, and lets an organization have its own without its owner; the
-- standing run ends an organization's, and once the brokerage's contract or the brokerage is over it gives an owner's
-- listing back as it stands, to go on being shown, to a review when it is of other land by then, or as closed as the
-- brokerage left it, and ends one no owner listed.
CREATE OR REPLACE FUNCTION listing.eraser_appends_only_a_closing() RETURNS trigger
    LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    -- Each is asked by itself: a statement is refused whole when its role may not read a part of it.
    IF session_user NOT IN ('foundation_listing_eraser', 'foundation_listing_holder') THEN
        RETURN NEW;
    END IF;
    IF EXISTS (
        SELECT FROM listing.listing_version prior JOIN listing.listing now USING (listing_id, version)
         WHERE prior.listing_id = NEW.listing_id AND prior.version = NEW.version - 1
           AND prior.contract = NEW.contract
           AND prior.published_at IS NOT DISTINCT FROM NEW.published_at
           AND prior.organization_id IS NOT DISTINCT FROM NEW.organization_id
           AND prior.organization_kind IS NOT DISTINCT FROM NEW.organization_kind
           AND ((NEW.publication = 'closed' AND NEW.revision = 'none' AND NEW.body = now.body
                 AND NEW.owner_member_id IS NOT DISTINCT FROM prior.owner_member_id
                 AND (NEW.organization_id IS NULL) = (session_user = 'foundation_listing_eraser')
                 AND NEW.closed_reason = CASE
                     WHEN prior.publication = 'closed' THEN prior.closed_reason
                     WHEN session_user = 'foundation_listing_eraser' THEN 'member_left'
                     ELSE 'organization_closed' END)
             OR (session_user = 'foundation_listing_eraser' AND NEW.organization_id IS NOT NULL
                 AND prior.owner_member_id IS NOT NULL AND NEW.owner_member_id IS NULL AND NEW.body = prior.body
                 AND (NEW.publication, NEW.revision) = (prior.publication, prior.revision)
                 AND NEW.closed_reason IS NOT DISTINCT FROM prior.closed_reason))) THEN
        RETURN NEW;
    END IF;
    -- The erasure run has no part of a contract, and may not read one's.
    IF session_user = 'foundation_listing_holder' THEN
        IF EXISTS (
        SELECT FROM listing.entrusted e
          JOIN listing.listing now ON now.listing_id = e.listing_id AND now.version = NEW.version - 1
          JOIN listing.listing_version prior ON prior.listing_id = now.listing_id AND prior.version = now.version
          LEFT JOIN listing.listing_version was ON was.listing_id = e.listing_id AND was.version = e.from_version
         WHERE e.listing_id = NEW.listing_id AND (now.publication = 'published' OR now.closed_reason = 'withdrawn')
           AND prior.contract = NEW.contract AND prior.published_at IS NOT DISTINCT FROM NEW.published_at
           AND CASE WHEN was.version IS NULL
                    THEN now.publication = 'published'
                         AND now.contract_ends_on < listing.today()
                         AND (NEW.publication, NEW.revision, NEW.closed_reason) = ('closed', 'none', 'withdrawn')
                         AND NEW.organization_id = prior.organization_id AND NEW.organization_kind = prior.organization_kind
                         AND NEW.owner_member_id IS NOT DISTINCT FROM prior.owner_member_id AND NEW.body = now.body
                    ELSE (now.contract_ends_on < listing.today()
                          OR EXISTS (SELECT FROM member.organization_ending o
                                      WHERE o.organization_id = e.organization_id AND (o.closed OR o.empty_since IS NOT NULL)))
                         AND CASE now.publication
                             WHEN 'published' THEN (NEW.publication, NEW.revision) IN (('published', 'none'), ('unpublished', 'in_review'))
                             ELSE (NEW.publication, NEW.revision, NEW.closed_reason) = ('closed', 'none', 'withdrawn') END
                         AND NEW.organization_id = was.organization_id AND NEW.organization_kind = was.organization_kind
                         AND NEW.owner_member_id IS NOT DISTINCT FROM member.in_charge(was.organization_id, was.owner_member_id)
                         AND NEW.body - 'transaction_method' - 'real_ownership_verified'
                             = now.body - 'transaction_method' - 'real_ownership_verified' END) THEN
            RETURN NEW;
        END IF;
    END IF;
    RAISE EXCEPTION 'a program ends a listing for its own reason or lets who it is of have it, and writes nothing else'
        USING ERRCODE = 'insufficient_privilege';
END;
$$;

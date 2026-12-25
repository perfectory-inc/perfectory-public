-- A listing's status said two things at once: what the public is shown and what is being changed. Its versions now say
-- them apart, its fields move to the contract's new shape (parcels and spaces, not assets), and what a listing is now
-- is one row (listing.listing), which its versions can make again. This deploy only adds: the release before reads the
-- old columns until it is gone, and the next deploy drops them.

-- No write comes between the reads and the writes below: they compare every version with what it was.
LOCK TABLE listing.listing_version, listing.listing_report, listing.listing_report_decision IN ACCESS EXCLUSIVE MODE;

-- An imported listing brought "the owner was checked" from a store where it meant that an office's listing was approved.
-- Only our own review says it: the others get a next version without it, all else as it was.
WITH life AS (
    SELECT *, coalesce(bool_or(status = 'published' AND prior = 'in_review') OVER (PARTITION BY listing_id), false) AS reviewed,
           max(version) OVER (PARTITION BY listing_id) AS newest
      FROM (SELECT v.*, lag(status) OVER (PARTITION BY listing_id ORDER BY version) AS prior FROM listing.listing_version v) v
)
INSERT INTO listing.listing_version (listing_id, version, status, published_at, updated_at, owner_member_id, brokerage_id,
                                     business_id, primary_pnu, place_id, contract, attributes, written_as, action)
SELECT listing_id, version + 1, status, published_at, updated_at, owner_member_id, brokerage_id, business_id, primary_pnu,
       place_id, contract, attributes - 'real_ownership_verified', 'system', 'import'
  FROM life WHERE version = newest AND NOT reviewed AND attributes->'real_ownership_verified' = 'true';

DO $$
DECLARE
    n bigint;
BEGIN
    -- One being changed as well still shows an older version that says it.
    SELECT count(*) INTO n FROM (
        SELECT DISTINCT ON (listing_id) listing_id, attributes FROM listing.listing_version
         WHERE status IN ('published', 'paused', 'closed') ORDER BY listing_id, version DESC) shown
     WHERE attributes->'real_ownership_verified' = 'true' AND NOT EXISTS (
        SELECT FROM listing.listing_version r JOIN listing.listing_version p ON p.listing_id = r.listing_id AND p.version = r.version - 1
         WHERE r.listing_id = shown.listing_id AND r.status = 'published' AND p.status = 'in_review');
    IF n > 0 THEN
        RAISE EXCEPTION '% shown listings still say the owner was checked without a review', n;
    END IF;
END $$;

ALTER TABLE listing.listing_version
    ADD COLUMN publication text CHECK (publication IN ('unpublished', 'published', 'closed')),
    ADD COLUMN revision text CHECK (revision IN ('none', 'draft', 'in_review', 'rejected')),
    ADD COLUMN closed_reason text CHECK (closed_reason IN ('sold', 'withdrawn', 'reported', 'member_left', 'organization_closed', 'discarded')),
    ADD COLUMN organization_id uuid,
    ADD COLUMN organization_kind text CHECK (organization_kind IN ('brokerage', 'business')),
    ADD COLUMN body jsonb,
    -- The transaction that wrote it. One who follows the versions reads up to the oldest transaction still running, so
    -- one that took its number first and was committed last is not passed over. The versions there are now are read
    -- already.
    ADD COLUMN written_tx xid8 NOT NULL DEFAULT '0';
ALTER TABLE listing.listing_version ALTER COLUMN written_tx SET DEFAULT pg_current_xact_id();

-- A pause and a publication become one: whether the listing's office or business is open is asked when it is read. What
-- tells them apart afterwards is the version's action, which the older versions did not record.
UPDATE listing.listing_version v
   SET action = CASE v.status WHEN 'paused' THEN 'pause' ELSE 'resume' END
  FROM listing.listing_version prior
 WHERE prior.listing_id = v.listing_id AND prior.version = v.version - 1 AND v.action IS NULL
   AND (prior.status, v.status) IN (('published', 'paused'), ('paused', 'published'));

WITH named AS (
    -- run: one more with each version the public was shown; 0 until the first.
    SELECT listing_id, version, status, action,
           count(*) FILTER (WHERE status IN ('published', 'paused', 'closed')) OVER life AS run,
           coalesce(bool_or(status IN ('published', 'paused')) OVER life, false) AS was_out
      FROM listing.listing_version
    WINDOW life AS (PARTITION BY listing_id ORDER BY version)
), stood AS (
    SELECT n.*, first_value(status) OVER r AS shown
      FROM named n WINDOW r AS (PARTITION BY listing_id, run ORDER BY version)
), closing AS (
    SELECT s.*, max(version) FILTER (WHERE status IN ('published', 'paused')) OVER life AS last_out
      FROM stood s WINDOW life AS (PARTITION BY listing_id ORDER BY version)
), began AS (
    -- Why it is closed is said by the version that closed it, not by one written after.
    SELECT listing_id, version, run, shown, status, was_out,
           (SELECT min(c.version) FROM listing.listing_version c
             WHERE c.listing_id = closing.listing_id AND c.status = 'closed'
               AND c.version > coalesce(closing.last_out, 0)) AS closed_at
      FROM closing
)
UPDATE listing.listing_version v
   SET publication = CASE WHEN b.run = 0 THEN 'unpublished' WHEN b.shown = 'closed' THEN 'closed' ELSE 'published' END,
       revision = CASE WHEN b.status IN ('draft', 'in_review', 'rejected') THEN b.status ELSE 'none' END,
       closed_reason = CASE WHEN b.run > 0 AND b.shown = 'closed' THEN CASE
           WHEN EXISTS (SELECT FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
                         WHERE r.listing_id = v.listing_id AND d.decision = 'take_down') THEN 'reported'
           WHEN c.action = 'erase' THEN 'member_left'
           WHEN c.action = 'wind_up' THEN 'organization_closed'
           WHEN NOT b.was_out THEN 'discarded'
           ELSE 'withdrawn' END END,
       organization_id = coalesce(v.brokerage_id, v.business_id),
       organization_kind = CASE WHEN v.brokerage_id IS NOT NULL THEN 'brokerage'
                                WHEN v.business_id IS NOT NULL THEN 'business' END
  FROM began b LEFT JOIN listing.listing_version c ON c.listing_id = b.listing_id AND c.version = b.closed_at
 WHERE b.listing_id = v.listing_id AND b.version = v.version;

-- A UUID (v8) of what `said` hashes to: its version and variant bits are there, or a reader that checks them refuses it.
CREATE FUNCTION pg_temp.uuid_of(said bytea) RETURNS uuid LANGUAGE sql IMMUTABLE AS $$
    SELECT encode(set_byte(set_byte(head, 6, (get_byte(head, 6) & 15) | 128), 8, (get_byte(head, 8) & 63) | 128), 'hex')::uuid
      FROM (SELECT substring(sha256(said) FROM 1 FOR 16) AS head) hashed
$$;
-- The id the public building document gives a unit of this register number (building_unit_id_for_register_pk).
CREATE FUNCTION pg_temp.unit_id(register_key text) RETURNS uuid LANGUAGE sql IMMUTABLE AS $$
    SELECT pg_temp.uuid_of('perfectory.catalog.building_unit.v1'::bytea || '\x00'::bytea || convert_to(register_key, 'UTF8'))
$$;

-- A version's fields in the contract's new shape. A line of land becomes its parcel's, a building's or a unit's a space;
-- the parcel the listing named its first comes first. Whether the land is sold was said by the lines of land alone:
-- a sale with one at every parcel its buildings stand on says all of it goes, and any other that never said still does
-- not. One of units alone says it is a part, the word their lines held.
CREATE FUNCTION pg_temp.body_of(listing uuid, first_pnu text, first_place text, was jsonb) RETURNS jsonb LANGUAGE sql AS $$
WITH line AS (
    SELECT asset, asset->>'asset_type' AS kind, coalesce(asset->>'pnu', first_pnu) AS pnu,
           row_number() OVER (ORDER BY asset->'is_primary' = 'true' DESC NULLS LAST, (asset->>'order_number')::numeric, ord) AS at
      FROM jsonb_array_elements(coalesce(was->'assets', '[]')) WITH ORDINALITY AS listed(asset, ord)
), named AS (
    SELECT first_pnu AS pnu, 0 AS at, first_place AS place_id, was->>'place_unresolved_reason' AS reason, NULL::jsonb AS land
    UNION ALL
    SELECT pnu, at, asset->>'place_id', asset->>'place_unresolved_reason', CASE kind WHEN 'land' THEN asset->'land_options' END FROM line
), parcel AS (
    SELECT min(at) AS at, jsonb_build_object('pnu', pnu)
           || CASE WHEN max(place_id) IS NULL THEN jsonb_build_object('place_unresolved_reason', coalesce(max(reason), 'pending'))
                   ELSE jsonb_build_object('place_id', max(place_id)) END
           || coalesce((SELECT jsonb_object_agg(key, said) FROM (
                  SELECT key, bool_or(value = 'true') AS said FROM named n, jsonb_each(n.land)
                   WHERE n.pnu = named.pnu GROUP BY key) utility), '{}') AS parcel
      FROM named WHERE pnu IS NOT NULL GROUP BY pnu
), space AS (
    SELECT at, kind = 'unit' OR asset ? 'part' AS a_part, pnu, jsonb_strip_nulls(jsonb_build_object(
               'space_id', pg_temp.uuid_of(convert_to(concat_ws(':', listing, pnu, asset->>'building_register_key', asset->>'unit_id', asset->'part',
                   row_number() OVER (PARTITION BY pnu, asset->>'building_register_key', asset->>'unit_id', asset->'part' ORDER BY at)), 'UTF8')),
               'pnu', pnu,
               'building_register_key', asset->'building_register_key',
               'unit_id', coalesce(asset->>'unit_id', CASE kind WHEN 'unit' THEN pg_temp.unit_id(asset->>'building_register_key')::text END),
               'name', asset->'part'->'unit_name',
               'floors', asset->'part'->'floors',
               'area_m2', asset->'part'->'area_m2',
               'facility_type', asset->'facility_type',
               'facilities', nullif((coalesce(asset->'building_options', '{}') || coalesce(asset->'unit_options', '{}'))
                                    - 'is_knowledge_center', '{}'))) AS space
      FROM line WHERE kind <> 'land'
)
SELECT coalesce((SELECT jsonb_object_agg(key, value)
                   FROM jsonb_each(was - ARRAY['assets', 'asset_type', 'occupancy_status', 'place_unresolved_reason'])
                  WHERE value <> 'null'), '{}')
    || jsonb_build_object('parcels', (SELECT coalesce(jsonb_agg(parcel ORDER BY at), '[]') FROM parcel),
                          'spaces', (SELECT coalesce(jsonb_agg(space ORDER BY at), '[]') FROM space))
    || CASE WHEN was->>'occupancy_status' IS NULL THEN '{}'
            ELSE jsonb_build_object('occupancy', jsonb_build_object('kind', was->'occupancy_status')) END
    || CASE WHEN was->>'scope' IS NOT NULL OR was->>'category' = 'land' OR NOT EXISTS (SELECT FROM space) THEN '{}'::jsonb
            WHEN (SELECT bool_and(kind = 'unit') FROM line WHERE kind <> 'land') THEN '{"scope": "part"}'
            WHEN was->>'deal_type' = 'sale' AND NOT EXISTS (
                SELECT FROM space WHERE a_part OR NOT EXISTS (SELECT FROM line WHERE kind = 'land' AND line.pnu = space.pnu))
                THEN '{"scope": "all"}'
            ELSE '{}' END
$$;

UPDATE listing.listing_version SET body = pg_temp.body_of(listing_id, primary_pnu, place_id, attributes);

-- squawk-ignore ban-drop-not-null -- while both run, the release before shows a listing written now to no one
ALTER TABLE listing.listing_version ALTER COLUMN status DROP NOT NULL;
-- squawk-ignore ban-drop-not-null -- read with the status alone
ALTER TABLE listing.listing_version ALTER COLUMN attributes DROP NOT NULL;
ALTER TABLE listing.listing_version
    -- The release before writes none of these: while both run, its write is refused, not lost.
    ADD CONSTRAINT listing_version_says_its_state_and_its_fields
        CHECK (publication IS NOT NULL AND revision IS NOT NULL AND jsonb_typeof(body) = 'object') NOT VALID,
    ADD CONSTRAINT listing_version_unpublished_is_being_made
        CHECK (NOT (publication = 'unpublished' AND revision = 'none')) NOT VALID,
    ADD CONSTRAINT listing_version_closed_says_why CHECK ((publication = 'closed') = (closed_reason IS NOT NULL)) NOT VALID,
    ADD CONSTRAINT listing_version_organization_has_its_kind
        CHECK ((organization_id IS NULL) = (organization_kind IS NULL)) NOT VALID;
CREATE INDEX listing_version_organization_activity ON listing.listing_version
    (organization_id, recorded_at DESC, listing_id, version DESC) WHERE organization_id IS NOT NULL;
-- What one who follows the versions has not read yet.
CREATE INDEX listing_version_written ON listing.listing_version (written_tx);

-- What each listing is now. Its versions say all of it but what the listing service reads elsewhere (its point, the
-- values it is filtered by, which version its photos were marked for) and the key it was made with.
CREATE FUNCTION listing.price_of(filterable jsonb) RETURNS double precision LANGUAGE sql IMMUTABLE AS $$
    SELECT (filterable->>CASE filterable->>'deal_type' WHEN 'sale' THEN 'sale_price_krw' ELSE 'monthly_rent_krw' END)::double precision
$$;
-- Which area's square metre a price is told by: the land's when land is dealt in (alone, or sold with the buildings on it),
-- the floor's for a lease, a unit, a part, and a building sold without its land. Neither's of a sale that never said
-- whether the land goes too, nor of a factory's lease that names no building.
CREATE FUNCTION listing.priced_by(filterable jsonb, body jsonb) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN NOT filterable ? 'form'
                THEN CASE WHEN filterable->>'deal_type' = 'sale' OR filterable->>'category' = 'land' THEN 'land' END
                WHEN filterable->>'deal_type' = 'lease' OR filterable->>'form' = 'unit_or_part' OR body->>'scope' = 'building_only'
                THEN 'floor'
                WHEN body->>'scope' = 'all' THEN 'land' END
$$;
CREATE TABLE listing.listing (
    listing_id uuid PRIMARY KEY,
    version integer NOT NULL CHECK (version >= 1),
    publication text NOT NULL CHECK (publication IN ('unpublished', 'published', 'closed')),
    revision text NOT NULL CHECK (revision IN ('none', 'draft', 'in_review', 'rejected')),
    published_version integer,
    revision_version integer,
    closed_reason text CHECK (closed_reason IN ('sold', 'withdrawn', 'reported', 'member_left', 'organization_closed', 'discarded')),
    organization_id uuid,
    organization_kind text CHECK (organization_kind IN ('brokerage', 'business')),
    owner_member_id uuid,
    visibility text,
    place_id text,
    pnu text,
    unresolved_reason text,
    point public.geometry(Point, 4326),
    address text,
    land_category_codes text[],
    area_m2 double precision,
    floor_area_m2 double precision,
    zone_codes text[],
    price_per_m2 double precision,
    last_trade_month integer,
    has_building boolean,
    place_read_at timestamptz,
    -- The contract's filters, small and apart: a filter does not unpack body, and a new one needs no migration.
    filterable jsonb NOT NULL,
    -- The fields of the last version that nothing of was being changed (the public's while it is published); of one
    -- there never was, the newest's. A change given up goes back to it.
    body jsonb NOT NULL,
    idempotency_key text,
    -- The version the photos at the edge were last opened for; 0 while that is not known, of one moved here.
    photos_marked_version integer,
    published_at timestamptz,
    updated_at timestamptz NOT NULL,
    -- What a list is put in order by and the screens show as it is: the price of a sale or of a month, the area told first
    -- (the floor's of one that offers a building, else the land's), and the price of a square metre.
    price_krw double precision GENERATED ALWAYS AS (listing.price_of(filterable)) STORED,
    main_area_m2 double precision GENERATED ALWAYS AS (CASE WHEN filterable ? 'form' THEN floor_area_m2 ELSE area_m2 END) STORED,
    unit_price_krw double precision GENERATED ALWAYS AS (nullif(listing.price_of(filterable), 0)
        / nullif(CASE listing.priced_by(filterable, body) WHEN 'land' THEN area_m2 WHEN 'floor' THEN floor_area_m2 END, 0)) STORED,
    CONSTRAINT unpublished_is_being_made CHECK (NOT (publication = 'unpublished' AND revision = 'none')),
    CONSTRAINT closed_says_why CHECK ((publication = 'closed') = (closed_reason IS NOT NULL)),
    CONSTRAINT published_names_its_version CHECK ((publication = 'published') = (published_version IS NOT NULL)),
    CONSTRAINT made_once UNIQUE (organization_id, owner_member_id, idempotency_key)
);
CREATE INDEX listing_published ON listing.listing (published_at DESC, listing_id DESC) WHERE publication = 'published';
CREATE INDEX listing_published_by_price ON listing.listing (coalesce(price_krw, 'Infinity'::double precision), listing_id)
    WHERE publication = 'published';
CREATE INDEX listing_published_by_price_down ON listing.listing (coalesce(price_krw, '-Infinity'::double precision) DESC, listing_id DESC)
    WHERE publication = 'published';
CREATE INDEX listing_published_by_area_down ON listing.listing (coalesce(main_area_m2, '-Infinity'::double precision) DESC, listing_id DESC)
    WHERE publication = 'published';
CREATE INDEX listing_published_by_unit_price ON listing.listing (coalesce(unit_price_krw, 'Infinity'::double precision), listing_id)
    WHERE publication = 'published';
-- How many listings a filter keeps, without which a filtered list is sorted whole and not read in one of the orders above.
CREATE STATISTICS listing.listing_filterable ON (filterable->>'category'), (filterable->>'deal_type'), (filterable->>'form'),
    ((filterable->>'sale_price_krw')::double precision), ((filterable->>'deposit_krw')::double precision),
    ((filterable->>'monthly_rent_krw')::double precision) FROM listing.listing;
CREATE INDEX listing_published_at ON listing.listing USING gist (point) WHERE publication = 'published';
CREATE INDEX listing_for_businesses_at ON listing.listing USING gist (point)
    WHERE publication = 'published' AND visibility = 'verified_business';
CREATE INDEX listing_of_owner ON listing.listing (owner_member_id, updated_at DESC, listing_id DESC);
CREATE INDEX listing_of_organization ON listing.listing (organization_id, updated_at DESC, listing_id DESC);
CREATE INDEX listing_at_number ON listing.listing (pnu) WHERE publication = 'published';
CREATE INDEX listing_at_parcel ON listing.listing USING gin ((body->'parcels') jsonb_path_ops);

INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, revision_version, closed_reason,
    organization_id, organization_kind, owner_member_id, visibility, place_id, pnu, unresolved_reason, filterable, body,
    photos_marked_version, published_at, updated_at)
SELECT n.listing_id, n.version, n.publication, n.revision, CASE n.publication WHEN 'published' THEN standing.version END,
       CASE WHEN n.revision <> 'none' THEN n.version END, n.closed_reason, n.organization_id, n.organization_kind, n.owner_member_id,
       said.body->>'visibility', said.body #>> '{parcels,0,place_id}', said.body #>> '{parcels,0,pnu}',
       said.body #>> '{parcels,0,place_unresolved_reason}',
       (SELECT coalesce(jsonb_object_agg(key, value), '{}') FROM jsonb_each(said.body) WHERE key IN
           ('category', 'transaction_method', 'deal_type', 'sale_price_krw', 'deposit_krw', 'monthly_rent_krw', 'price_negotiable'))
       || CASE WHEN said.body->>'scope' = 'part' OR EXISTS (SELECT FROM jsonb_array_elements(said.body->'spaces') space
                                                             WHERE space ?| ARRAY['unit_id', 'floors', 'area_m2', 'name'])
                    THEN '{"form": "unit_or_part"}'::jsonb
               WHEN said.body->'spaces' <> '[]' THEN '{"form": "whole_building"}'
               ELSE '{}' END,
       said.body, 0, CASE n.publication WHEN 'published' THEN coalesce(n.published_at, n.updated_at) ELSE n.published_at END, n.updated_at
  FROM (SELECT DISTINCT ON (listing_id) * FROM listing.listing_version ORDER BY listing_id, version DESC) n
  LEFT JOIN LATERAL (SELECT version, body FROM listing.listing_version s
                      WHERE s.listing_id = n.listing_id AND s.revision = 'none' ORDER BY version DESC LIMIT 1) standing ON true
  CROSS JOIN LATERAL (SELECT coalesce(standing.body, n.body) AS body) said;

-- A report names the organization the listing was of, and a take-down whether it closed the listing or found it closed.
ALTER TABLE listing.listing_report ADD COLUMN organization_id uuid;
UPDATE listing.listing_report SET organization_id = coalesce(brokerage_id, business_id);
ALTER TABLE listing.listing_report_decision
    ADD COLUMN listing_closed boolean,
    ADD COLUMN written_tx xid8 NOT NULL DEFAULT '0';
ALTER TABLE listing.listing_report_decision ALTER COLUMN written_tx SET DEFAULT pg_current_xact_id();
CREATE INDEX listing_report_decision_written ON listing.listing_report_decision (written_tx);
UPDATE listing.listing_report_decision d SET listing_closed = (e.payload->>'listing_closed')::boolean
  FROM listing.outbox_event e
 WHERE e.type = 'listing_report.decided.v1' AND (e.payload->>'report_id')::uuid = d.report_id;
CREATE OR REPLACE VIEW listing.posting_restriction AS
    SELECT r.owner_member_id, r.brokerage_id, d.restrict_until AS until, d.report_id, r.business_id,
           coalesce(r.organization_id, r.brokerage_id, r.business_id) AS organization_id
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id)
     WHERE d.restrict_until IS NOT NULL;

-- News of the last week whose member was not told yet is news to the member service's new reading too: it carries this
-- transaction's number, where all told before it is 0. The relay delivers no more of it.
UPDATE listing.listing_version v SET written_tx = pg_current_xact_id()
  FROM listing.outbox_event e
 WHERE e.type = 'listing.version.appended.v1' AND (e.payload->>'listing_id')::uuid = v.listing_id
   AND (e.payload->>'version')::integer = v.version AND e.occurred_at > now() - interval '7 days'
   AND NOT EXISTS (SELECT FROM member.notification n WHERE n.notification_id = e.event_id);
UPDATE listing.listing_report_decision d SET written_tx = pg_current_xact_id()
  FROM listing.outbox_event e
 WHERE e.type = 'listing_report.decided.v1' AND (e.payload->>'report_id')::uuid = d.report_id
   AND e.occurred_at > now() - interval '7 days'
   AND NOT EXISTS (SELECT FROM member.notification n
                    WHERE n.notification_id IN (e.event_id, md5(e.event_id::text || ':owner')::uuid));
UPDATE listing.outbox_event SET published_at = now() WHERE published_at IS NULL;

-- Up to which transaction's news of listings the member service told its members.
CREATE TABLE member.listing_news (
    only_one boolean PRIMARY KEY DEFAULT true CHECK (only_one),
    read_to xid8 NOT NULL,
    read_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO member.listing_news (read_to) VALUES ('1');

-- What the member service reads of a listing, and no more: whose it is and where its newest version is, what a review
-- said of it, and what a decision on a report did.
CREATE VIEW listing.listing_of AS
    SELECT l.listing_id, l.owner_member_id, l.organization_id, l.organization_kind,
           v.body #>> '{parcels,0,place_id}' AS place_id,
           CASE WHEN l.publication = 'closed' AND l.revision = 'none' THEN v.recorded_at END AS closed_at
      FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version);
CREATE VIEW listing.review_news AS
    SELECT v.listing_id, v.version, v.written_tx, v.recorded_at, v.owner_member_id, v.organization_id, v.revision = 'none' AS approved,
           v.body->>'visibility' AS visibility, v.publication = 'published' AS still_shown
      FROM listing.listing_version v
      JOIN listing.listing_version prior ON prior.listing_id = v.listing_id AND prior.version = v.version - 1
     WHERE prior.revision = 'in_review' AND (v.revision = 'rejected' OR (v.publication = 'published' AND v.revision = 'none'));
CREATE VIEW listing.report_news AS
    SELECT r.report_id, r.listing_id, r.reporter_member_id, r.owner_member_id, r.organization_id, r.reason,
           d.decision, d.restrict_until, d.listing_closed, d.written_tx, d.decided_at
      FROM listing.listing_report r JOIN listing.listing_report_decision d USING (report_id);

-- When an organization's listings end: it is closed for good, or no one has been in it since empty_since (null while
-- someone is). One suspended is still in it, and one who left may come back for a while (after_leave_days), with their
-- places. A place whose member was erased tells nothing any more, and no one can come back to it.
CREATE VIEW member.organization_ending AS
SELECT o.organization_id, s.standing = 'closed' AS closed,
       CASE WHEN NOT coalesce(seats.taken, false) THEN greatest(o.recorded_at, seats.left_last) END AS empty_since
  FROM member.organization o
  JOIN member.organization_standing s USING (organization_id)
 CROSS JOIN LATERAL (
    SELECT bool_or(m.active AND p.left_at IS NULL) AS taken,
           max(least(CASE WHEN NOT m.active THEN v.recorded_at END, p.left_at)) AS left_last
      FROM member.membership m
      JOIN member.membership_version v USING (organization_id, member_id, version)
      JOIN member.member p USING (member_id)
     WHERE m.organization_id = o.organization_id) seats;

-- The erasure and the standing run write only what is theirs, one rule for both roles. The erasure run ends an old
-- listing of no organization with the fields it stood with, and lets an organization have its own without its owner; the
-- standing run ends an organization's.
CREATE OR REPLACE FUNCTION listing.eraser_appends_only_a_closing() RETURNS trigger
    LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$
BEGIN
    IF session_user IN ('foundation_listing_eraser', 'foundation_listing_holder') AND NOT EXISTS (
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
        RAISE EXCEPTION 'a program ends a listing for its own reason or lets its organization have it, and writes nothing else'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;
-- The function above holds that role too; the next deploy drops this one and its trigger.
CREATE OR REPLACE FUNCTION listing.holder_appends_only_a_pause_or_a_resume() RETURNS trigger
    LANGUAGE plpgsql SET search_path = listing, pg_temp AS $$ BEGIN RETURN NEW; END; $$;

CREATE OR REPLACE FUNCTION listing.listing_ids_past_retention(keep_days integer) RETURNS uuid[]
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
BEGIN
    IF keep_days IS NULL OR keep_days < 1 THEN
        RAISE EXCEPTION 'a retention is a positive number of days' USING ERRCODE = 'invalid_parameter_value';
    END IF;
    RETURN (SELECT coalesce(array_agg(listing_id ORDER BY listing_id), '{}')
              FROM listing.listing_of WHERE closed_at < now() - make_interval(days => keep_days));
END;
$$;

CREATE OR REPLACE FUNCTION listing.photos_past_retention(keep_days integer) RETURNS text[]
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
    WITH gone AS (SELECT unnest(listing.listing_ids_past_retention(keep_days)) AS listing_id)
    SELECT coalesce(array_agg(DISTINCT photo ORDER BY photo), '{}')
      FROM listing.listing_version v
      JOIN gone USING (listing_id),
           jsonb_array_elements_text(coalesce(v.body->'photos', '[]')) AS photo
     WHERE NOT EXISTS (SELECT FROM listing.listing_version kept
                        WHERE kept.listing_id NOT IN (SELECT listing_id FROM gone)
                          AND kept.body->'photos' ? photo);
$$;

CREATE OR REPLACE FUNCTION listing.listings_past_retention(keep_days integer) RETURNS SETOF uuid
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    gone uuid[];
BEGIN
    -- No write appends a version between the choice and the delete: a listing reopened then would lose it.
    LOCK TABLE listing.listing, listing.listing_version IN SHARE ROW EXCLUSIVE MODE;
    gone := listing.listing_ids_past_retention(keep_days);
    DELETE FROM listing.outbox_event
     WHERE type = 'listing.version.appended.v1' AND (payload->>'listing_id')::uuid = ANY (gone);
    DELETE FROM listing.listing WHERE listing_id = ANY (gone);
    DELETE FROM listing.listing_version WHERE listing_id = ANY (gone);
    RETURN QUERY SELECT unnest(gone);
END;
$$;

CREATE OR REPLACE FUNCTION listing.listing_version_head() RETURNS text
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = listing, pg_temp AS $$
    SELECT count(*) || ':' || coalesce(max(recorded_at)::text, '') FROM listing.listing_version
$$;

CREATE OR REPLACE FUNCTION listing.old_listing_gets_its_owner(old_listing uuid, owner uuid, brokerage uuid, business uuid)
    RETURNS text LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    held listing.listing;
    kind CONSTANT text := CASE WHEN brokerage IS NOT NULL THEN 'brokerage' WHEN business IS NOT NULL THEN 'business' END;
BEGIN
    SELECT * INTO held FROM listing.listing WHERE listing_id = old_listing FOR UPDATE;
    IF NOT FOUND THEN
        RETURN 'not_held';
    ELSIF held.owner_member_id IS NOT NULL OR held.organization_id IS NOT NULL THEN
        RETURN 'already_owned';
    ELSIF owner IS NULL OR NOT EXISTS (SELECT FROM member.gongzzang_import i WHERE i.member_id = owner) THEN
        RETURN 'no_member';
    ELSIF NOT EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = owner) THEN
        RETURN 'member_not_acting';
    ELSIF brokerage IS NOT NULL
          AND NOT EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = brokerage) THEN
        RETURN 'office_not_acting';
    END IF;
    INSERT INTO listing.listing_version (listing_id, version, publication, revision, closed_reason, organization_id,
        organization_kind, owner_member_id, contract, body, published_at, updated_at, written_as, action)
    SELECT listing_id, version + 1, publication, revision, closed_reason, coalesce(brokerage, business), kind, owner,
           contract, body, published_at, updated_at, 'system', 'import'
      FROM listing.listing_version WHERE listing_id = old_listing AND version = held.version;
    UPDATE listing.listing SET version = version + 1, organization_id = coalesce(brokerage, business), organization_kind = kind,
           owner_member_id = owner,
           published_version = CASE WHEN publication = 'published' AND revision = 'none' THEN version + 1 ELSE published_version END,
           revision_version = CASE WHEN revision <> 'none' THEN version + 1 END
     WHERE listing_id = old_listing;
    RETURN 'linked';
END;
$$;

DO $$
DECLARE
    wrong bigint; versions bigint; listings bigint;
BEGIN
    -- The new columns and the action alone make each version's old status again.
    WITH marked AS (
        SELECT listing_id, status, publication, revision, brokerage_id, business_id,
               max(version) FILTER (WHERE action = 'pause') OVER life AS paused_at,
               max(version) FILTER (WHERE action = 'resume' OR publication = 'closed') OVER life AS opened_at
          FROM listing.listing_version WINDOW life AS (PARTITION BY listing_id ORDER BY version)
    )
    SELECT count(*) FILTER (WHERE status IS DISTINCT FROM CASE
               WHEN revision <> 'none' THEN revision
               WHEN publication = 'closed' THEN 'closed'
               WHEN paused_at > coalesce(opened_at, 0) THEN 'paused'
               ELSE 'published' END OR (brokerage_id IS NOT NULL AND business_id IS NOT NULL)),
           count(*), count(DISTINCT listing_id)
      INTO wrong, versions, listings FROM marked;
    IF wrong > 0 THEN
        RAISE EXCEPTION '% of % listing versions do not read back as what they were', wrong, versions;
    END IF;

    -- What was shown is shown, to the same readers and with the same photos and price, and nothing else is: but a
    -- listing whose office or business is closed though no run had paused it, or open though none had resumed it.
    WITH was AS (
        SELECT s.*, status = 'published' AND CASE WHEN brokerage_id IS NOT NULL
                   THEN EXISTS (SELECT FROM member.acting_brokerage o WHERE o.brokerage_id = s.brokerage_id)
                   ELSE owner_member_id IS NULL OR EXISTS (SELECT FROM member.acting_member m WHERE m.member_id = s.owner_member_id)
               END AS seen
          FROM (SELECT DISTINCT ON (listing_id) * FROM listing.listing_version
                 WHERE status IN ('published', 'paused', 'closed') ORDER BY listing_id, version DESC) s
    ), now AS (
        SELECT l.*, EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = l.organization_id) AS open,
               l.owner_member_id IS NULL OR EXISTS (SELECT FROM member.acting_member m WHERE m.member_id = l.owner_member_id) AS acting
          FROM listing.listing l
    ), both_ways AS (
        SELECT coalesce(was.status IN ('published', 'paused'), false) AS was_out, now.publication = 'published' AS is_out,
               coalesce(was.seen, false) AS was_seen,
               now.publication = 'published' AND CASE WHEN now.organization_id IS NULL THEN acting ELSE open END AS is_seen,
               was.status, open, acting, now.organization_id,
               (was.version, was.attributes->'visibility', was.attributes->'photos', was.attributes->'sale_price_krw', was.primary_pnu)
                   IS DISTINCT FROM (now.published_version, now.body->'visibility', now.body->'photos', now.body->'sale_price_krw', now.pnu)
                   AS says_else
          FROM now LEFT JOIN was USING (listing_id)
    )
    SELECT count(*) INTO wrong FROM both_ways
     WHERE was_out <> is_out OR (is_out AND says_else)
        OR (was_seen AND NOT is_seen AND (organization_id IS NULL OR open))
        OR (is_seen AND NOT was_seen AND status = 'published' AND acting);
    IF wrong > 0 THEN
        RAISE EXCEPTION '% of % listings are not shown as they were', wrong, listings;
    END IF;
    RAISE NOTICE '% versions of % listings moved', versions, listings;
END $$;

-- A broker office and a business are one thing, an organization; a member's place in one, their claim to one and their
-- papers are one table each. The old tables' rows are copied here, in this one transaction: a row that cannot move stops
-- it all. The release before this one still reads the old tables until the service moves, so they stay, but takes no more
-- writes to them: one would be lost to the new tables, and a member who was removed would still be in. A later migration
-- drops them.
--
-- What an organization, a place, a claim or a paper may become is decided in services/foundation-member-api
-- (organization, membership, claim, document). Here is what no code may get wrong: a member is never in both kinds, a
-- place now is the newest version of its history, a member waits on one claim to a business, a paper is read once at a time,
-- and what was read of a paper goes with it.

-- First, so that no row is written between its copy and the commit.
CREATE FUNCTION member.its_rows_have_moved() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'member.% has moved to its new table and takes no more writes', TG_TABLE_NAME
        USING ERRCODE = 'object_not_in_prerequisite_state';
END;
$$;
DO $$
DECLARE
    moved text;
BEGIN
    FOREACH moved IN ARRAY ARRAY['brokerage', 'brokerage_membership_version', 'brokerage_invite', 'brokerage_claim_failure',
        'business', 'business_membership_version', 'business_standing', 'business_claim', 'business_claim_place',
        'business_claim_decision', 'business_claim_review', 'business_certificate', 'business_certificate_attempt',
        'broker_document', 'paper_masking', 'title_deed_place', 'title_deed_reading']
    LOOP
        EXECUTE format('CREATE TRIGGER its_rows_have_moved BEFORE INSERT OR UPDATE OR DELETE ON member.%I '
                       'FOR EACH ROW EXECUTE FUNCTION member.its_rows_have_moved()', moved);
    END LOOP;
END;
$$;

CREATE TABLE member.organization (
    -- The brokerage_id or business_id it had, which the listings name.
    organization_id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('brokerage', 'business')),
    -- A broker office's registration number is its district's own; a business's is the country's.
    sigungu_code text CHECK (length(btrim(sigungu_code)) > 0),
    registration_number text NOT NULL CHECK (length(btrim(registration_number)) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT an_office_is_in_a_district CHECK ((kind = 'brokerage') = (sigungu_code IS NOT NULL)),
    CONSTRAINT a_businesss_number_is_ten_digits CHECK (kind = 'brokerage' OR registration_number ~ '^[0-9]{10}$'),
    UNIQUE NULLS NOT DISTINCT (kind, sigungu_code, registration_number),
    -- What a place in it names, to keep a member in one kind.
    UNIQUE (organization_id, kind)
);

-- The history of each member's place in each organization, the record: only added to.
CREATE TABLE member.membership_version (
    organization_id uuid NOT NULL REFERENCES member.organization (organization_id),
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    version integer NOT NULL CHECK (version >= 1),
    role text NOT NULL CHECK (role IN ('representative', 'broker', 'assistant')),
    active boolean NOT NULL,
    ended_reason text CHECK (ended_reason IN ('removed', 'resigned', 'replaced', 'member_left', 'organization_closed')),
    -- What they joined on; a later version keeps it.
    verified_through text NOT NULL CHECK (verified_through IN ('roster', 'nts', 'invite', 'staff', 'import')),
    -- The roster's row of them, when it proved them.
    roster_person_id bigint,
    claim_id uuid,
    -- Who wrote this version: a member, staff with their note, or neither (the service itself).
    by_member_id uuid,
    by_staff_id text CHECK (length(btrim(by_staff_id)) > 0),
    note text CHECK (length(btrim(note)) BETWEEN 1 AND 2000),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, member_id, version),
    CONSTRAINT a_place_ends_for_a_reason CHECK (active = (ended_reason IS NULL)),
    CONSTRAINT staff_say_why CHECK ((by_staff_id IS NULL) = (note IS NULL)),
    CONSTRAINT one_writes_a_version CHECK (by_staff_id IS NULL OR by_member_id IS NULL)
);
CREATE INDEX membership_version_member ON member.membership_version (member_id);

-- Each member's place now: the newest version, kept by the trigger below and written by no one else.
CREATE TABLE member.membership (
    organization_id uuid NOT NULL,
    member_id uuid NOT NULL,
    kind text NOT NULL,
    version integer NOT NULL,
    role text NOT NULL,
    active boolean NOT NULL,
    verified_through text NOT NULL,
    -- When they last came in.
    joined_at timestamptz NOT NULL,
    PRIMARY KEY (organization_id, member_id),
    FOREIGN KEY (organization_id, kind) REFERENCES member.organization (organization_id, kind),
    -- It goes with its history.
    FOREIGN KEY (organization_id, member_id, version)
        REFERENCES member.membership_version (organization_id, member_id, version) ON DELETE CASCADE,
    CONSTRAINT a_business_has_its_representative_alone CHECK (kind = 'brokerage' OR role = 'representative'),
    CONSTRAINT a_member_is_in_one_kind EXCLUDE USING gist (member_id WITH =, kind WITH <>) WHERE (active)
);
CREATE INDEX membership_member ON member.membership (member_id) WHERE active;
CREATE INDEX membership_organization ON member.membership (organization_id) WHERE active;

CREATE FUNCTION member.a_place_is_its_newest_version() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    INSERT INTO member.membership AS now
        (organization_id, member_id, kind, version, role, active, verified_through, joined_at)
    SELECT NEW.organization_id, NEW.member_id, o.kind, NEW.version, NEW.role, NEW.active, NEW.verified_through,
           NEW.recorded_at
      FROM member.organization o WHERE o.organization_id = NEW.organization_id
    ON CONFLICT (organization_id, member_id) DO UPDATE
       SET version = excluded.version, role = excluded.role, active = excluded.active,
           verified_through = excluded.verified_through,
           joined_at = CASE WHEN now.active THEN now.joined_at ELSE excluded.joined_at END
     WHERE now.version < excluded.version;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_place_is_its_newest_version() FROM PUBLIC;
CREATE TRIGGER a_place_is_its_newest_version AFTER INSERT ON member.membership_version
    FOR EACH ROW EXECUTE FUNCTION member.a_place_is_its_newest_version();
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.membership_version
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();

-- A member's claim to an organization, as it stands now; each of its moves is a row of claim_decision.
CREATE TABLE member.claim (
    claim_id uuid PRIMARY KEY,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    kind text NOT NULL CHECK (kind IN ('brokerage', 'business')),
    registration_number text NOT NULL CHECK (length(btrim(registration_number)) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    state text NOT NULL CHECK (state IN ('checking', 'waiting', 'joined', 'refused')),
    -- Why it waits or was refused, the service's words; staff's alone.
    state_reason text CHECK (length(btrim(state_reason)) > 0),
    organization_id uuid REFERENCES member.organization (organization_id),
    -- What the tax office confirmed, but for the fields in unconfirmed. A claim refused at once keeps none of it.
    opened_on date,
    trade_name text CHECK (length(btrim(trade_name)) BETWEEN 1 AND 200),
    address text CHECK (length(btrim(address)) BETWEEN 1 AND 300),
    address_unit text CHECK (length(btrim(address_unit)) > 0),
    sector text CHECK (length(btrim(sector)) BETWEEN 1 AND 100),
    item text CHECK (length(btrim(item)) BETWEEN 1 AND 100),
    corporate_registration_number text CHECK (corporate_registration_number ~ '^[0-9]{13}$'),
    -- The representative's name the tax office confirmed, sealed with the claimant's key: it is asked again by it.
    -- None of a claim that moved here, whose name was never kept.
    representative_name bytea,
    -- The fields the tax office did not confirm: the certificate stands for them, or they are why it was refused.
    unconfirmed text[] NOT NULL DEFAULT '{}',
    -- Its papers. They end before the claim does (privacy-retention ownership_document), so these name them by id only.
    certificate_id uuid,
    power_of_attorney_id uuid,
    seal_certificate_id uuid,
    -- Where its address is, written once by the roster lane.
    pnu text CHECK (pnu ~ '^[0-9]{19}$'),
    place_id text CHECK (length(btrim(place_id)) > 0),
    unresolved_reason text,
    placed_at timestamptz,
    CONSTRAINT only_a_claim_that_waits_or_was_refused_says_why
        CHECK ((state IN ('waiting', 'refused')) = (state_reason IS NOT NULL)),
    CONSTRAINT a_joined_claim_names_where CHECK ((state = 'joined') = (organization_id IS NOT NULL)),
    CONSTRAINT a_business_claim_keeps_what_was_confirmed CHECK (kind = 'brokerage' OR state = 'refused'
        OR (opened_on IS NOT NULL AND trade_name IS NOT NULL AND address IS NOT NULL)),
    CONSTRAINT a_businesss_number_is_ten_digits CHECK (kind = 'brokerage' OR registration_number ~ '^[0-9]{10}$'),
    CONSTRAINT a_certificate_stands_for_what_was_not_confirmed
        CHECK (state = 'refused' OR cardinality(unconfirmed) = 0 OR certificate_id IS NOT NULL),
    CONSTRAINT an_agent_brings_both_papers CHECK ((power_of_attorney_id IS NULL) = (seal_certificate_id IS NULL)),
    CONSTRAINT a_place_or_why_not
        CHECK (CASE WHEN placed_at IS NULL THEN num_nonnulls(pnu, place_id, unresolved_reason) = 0
                    ELSE (place_id IS NULL) <> (unresolved_reason IS NULL) END)
);
CREATE UNIQUE INDEX claim_waits_once ON member.claim (member_id, kind, registration_number)
    WHERE state IN ('checking', 'waiting');
CREATE INDEX claim_member ON member.claim (member_id, recorded_at DESC);
CREATE INDEX claim_organization ON member.claim (organization_id);
CREATE INDEX claim_waiting ON member.claim (recorded_at) WHERE state = 'waiting';
CREATE INDEX claim_checking ON member.claim (recorded_at) WHERE state = 'checking';

-- One row a time a claim moved, only added to.
CREATE TABLE member.claim_decision (
    claim_id uuid NOT NULL REFERENCES member.claim (claim_id) ON DELETE CASCADE,
    step smallint NOT NULL CHECK (step >= 1),
    state text NOT NULL CHECK (state IN ('waiting', 'joined', 'refused')),
    state_reason text CHECK (length(btrim(state_reason)) > 0),
    -- The roster office it met, and by what.
    office_sigungu_code text,
    office_registration_number text,
    matched_by text CHECK (matched_by IN ('trade_name', 'representative', 'sector')),
    -- What the tax office said of each earlier representative: [{member_id, still_represents, asked_at}].
    representatives jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(representatives) = 'array'),
    -- Staff's decision: who, their note and the readings they saw.
    by_staff_id text CHECK (length(btrim(by_staff_id)) > 0),
    note text CHECK (length(btrim(note)) BETWEEN 1 AND 2000),
    reading_ids uuid[] NOT NULL DEFAULT '{}',
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (claim_id, step),
    CONSTRAINT only_a_wait_or_a_refusal_says_why CHECK ((state <> 'joined') = (state_reason IS NOT NULL)),
    CONSTRAINT an_office_is_named_whole CHECK ((office_sigungu_code IS NULL) = (office_registration_number IS NULL)),
    CONSTRAINT staff_say_why CHECK ((by_staff_id IS NULL) = (note IS NULL))
);

-- A paper a member uploaded, kept painted.
CREATE TABLE member.document (
    document_id uuid PRIMARY KEY,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    kind text NOT NULL CHECK (kind IN
        ('business_certificate', 'title_deed', 'power_of_attorney', 'seal_certificate', 'other')),
    -- What the old Gongzzang called a paper that is none of these.
    old_kind text CHECK (length(btrim(old_kind)) > 0),
    source text NOT NULL DEFAULT 'upload' CHECK (source IN ('upload', 'import')),
    object_key text NOT NULL UNIQUE CHECK (length(btrim(object_key)) > 0),
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    media_type text NOT NULL CHECK (media_type IN ('image/jpeg', 'image/png', 'application/pdf')),
    bytes integer NOT NULL CHECK (bytes > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    -- When its file was in the store. A row without it for an hour is an upload that broke off, and goes with its file.
    stored_at timestamptz,
    CONSTRAINT another_paper_says_what_it_was CHECK ((kind = 'other') = (old_kind IS NOT NULL))
);
CREATE INDEX document_member ON member.document (member_id, recorded_at DESC);
CREATE INDEX document_recorded ON member.document (recorded_at DESC, document_id);
CREATE INDEX document_unstored ON member.document (recorded_at) WHERE stored_at IS NULL;
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.document
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();

-- One time a paper was read by the machine, or painted by staff. It is written once more when it starts and once when it
-- finishes; the newest finished one says how the paper reads. All of them go with their paper.
CREATE TABLE member.document_reading (
    reading_id uuid PRIMARY KEY,
    document_id uuid NOT NULL REFERENCES member.document (document_id) ON DELETE CASCADE,
    done_by text NOT NULL CHECK (done_by IN ('machine', 'staff')),
    -- Who asked for it to be read again, or painted it; none for the first reading of an upload.
    by_staff_id text CHECK (length(btrim(by_staff_id)) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz,
    pages smallint CHECK (pages >= 0),
    -- The fields its kind is read for that were not read.
    unread_fields text[],
    unread_reason text CHECK (unread_reason IN ('not_opened', 'no_text', 'refused', 'no_answer')),
    -- Why staff paint it themselves.
    waits_for text CHECK (waits_for IN ('unread', 'still_shown', 'unsure')),
    -- The SHA-256 of the rules that read it: a paper sent again is read again when they are others now.
    rules text CHECK (rules ~ '^[0-9a-f]{64}$'),
    -- Left to staff without the machine, the day's reading being used up: its pages are none of the day's.
    held boolean NOT NULL DEFAULT false,
    -- Everything read, sealed with the member's key.
    read_values bytea,
    -- A title deed's or a power of attorney's address, for the roster lane, which writes once where it is.
    address text CHECK (length(btrim(address)) BETWEEN 1 AND 300),
    pnu text CHECK (pnu ~ '^[0-9]{19}$'),
    place_id text CHECK (length(btrim(place_id)) > 0),
    unresolved_reason text,
    placed_at timestamptz,
    CONSTRAINT what_was_read_is_known_when_it_finishes CHECK (CASE WHEN finished_at IS NULL
        THEN num_nonnulls(pages, unread_fields, unread_reason, waits_for, rules, read_values, address) = 0 AND NOT held
        ELSE pages IS NOT NULL AND unread_fields IS NOT NULL END),
    CONSTRAINT it_starts_before_it_finishes CHECK (finished_at IS NULL OR started_at <= finished_at),
    CONSTRAINT staff_paint_and_leave_nothing_waiting
        CHECK (done_by = 'machine' OR (by_staff_id IS NOT NULL AND waits_for IS NULL)),
    CONSTRAINT a_place_or_why_not
        CHECK (CASE WHEN placed_at IS NULL THEN num_nonnulls(pnu, place_id, unresolved_reason) = 0
                    ELSE address IS NOT NULL AND (place_id IS NULL) <> (unresolved_reason IS NULL) END)
);
CREATE INDEX document_reading_document ON member.document_reading (document_id, recorded_at DESC);
-- A paper waits to be read, or is read, once at a time.
CREATE UNIQUE INDEX document_reading_waiting ON member.document_reading (document_id) WHERE finished_at IS NULL;

-- What a cut roster file leaves out of a district is no word on its offices (real_estate_broker_lookup_load.rs):
-- each keeps what the roster last said until it is in the file again.
CREATE TABLE member.roster_gap (
    load_id bigint NOT NULL REFERENCES member.real_estate_broker_lookup_load (id),
    sigungu_code text NOT NULL,
    held integer NOT NULL CHECK (held > 0),
    lost integer NOT NULL CHECK (lost > 0),
    PRIMARY KEY (load_id, sigungu_code)
);

-- ---------------------------------------------------------------------------------------------------------------------
-- The old rows.

INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number, recorded_at)
SELECT brokerage_id, 'brokerage', sigungu_code, registration_no, recorded_at FROM member.brokerage
UNION ALL SELECT business_id, 'business', NULL, business_no, recorded_at FROM member.business;

-- A place and its end. Until 12-25 one asked to join an office, and a request and its refusal are versions there too: they
-- held no place, and the audit keeps them.
CREATE TEMPORARY TABLE office_place ON COMMIT DROP AS
SELECT * FROM (
    SELECT v.*, lag(active) OVER (PARTITION BY brokerage_id, member_id ORDER BY version) AS held
      FROM member.brokerage_membership_version v) versions
 WHERE active OR held;

DO $$
DECLARE
    stopped bigint;
BEGIN
    SELECT count(*) INTO stopped FROM member.brokerage_membership_current WHERE pending;
    IF stopped > 0 THEN
        RAISE EXCEPTION '% requests to join an office still wait: they have no place in the new tables', stopped;
    END IF;
    SELECT count(*) INTO stopped FROM office_place WHERE verified_by IS NULL;
    IF stopped > 0 THEN
        RAISE EXCEPTION '% office memberships do not say what they were verified through', stopped;
    END IF;
END;
$$;

-- An ended version's reason is its audit event's, written in the same transaction and so at the same instant.
CREATE TEMPORARY TABLE ended ON COMMIT DROP AS
SELECT v.organization_id, v.member_id, v.version,
       (SELECT min(CASE WHEN e.action IN ('brokerage.remove', 'brokerage.staff_remove', 'business.staff_remove') THEN 'removed'
                        WHEN e.action IN ('business.taken_over', 'business.import_superseded') THEN 'replaced'
                        -- A business that turned out to be a broker office did not close.
                        WHEN e.after->>'why' = 'broker_office' THEN 'removed'
                        ELSE 'organization_closed' END)
          FROM member.audit_event e
         WHERE e.object_id = v.member_id::text AND e.occurred_at = v.recorded_at
           AND coalesce(e.after->>'brokerage_id', e.after->>'business_id') = v.organization_id::text
           AND e.action IN ('brokerage.remove', 'brokerage.staff_remove', 'brokerage.standing_end', 'business.taken_over',
                            'business.staff_remove', 'business.standing_end', 'business.import_superseded')) AS reason
  FROM (SELECT brokerage_id AS organization_id, member_id, version, recorded_at
          FROM office_place WHERE NOT active
        UNION ALL SELECT business_id, member_id, version, recorded_at
          FROM member.business_membership_version WHERE NOT active) v;

DO $$
DECLARE
    unsaid bigint;
BEGIN
    SELECT count(*) INTO unsaid FROM ended WHERE reason IS NULL;
    IF unsaid > 0 THEN
        RAISE EXCEPTION '% ended memberships have no audit event that says why', unsaid;
    END IF;
END;
$$;

INSERT INTO member.membership_version (organization_id, member_id, version, role, active, ended_reason,
    verified_through, roster_person_id, by_member_id, by_staff_id, note, recorded_at)
SELECT v.organization_id, v.member_id, v.version, v.role, v.active, e.reason,
       CASE v.joined_by WHEN 'registry' THEN 'roster' WHEN 'vworld_live' THEN 'roster'
                        WHEN 'gongzzang-import' THEN 'import' ELSE v.joined_by END,
       v.roster_person_id, v.decided_by,
       -- A representative's change of someone staff placed copied staff's note; the version before still has it.
       CASE WHEN v.decided_by IS NULL THEN v.staff_subject END,
       CASE WHEN v.decided_by IS NULL THEN v.staff_evidence END, v.recorded_at
  FROM (SELECT brokerage_id AS organization_id, member_id, version, role, active,
               -- An ended version said what ended it; what they joined on is the version's before.
               CASE WHEN active THEN verified_by
                    ELSE coalesce(lag(verified_by) OVER (PARTITION BY brokerage_id, member_id ORDER BY version), verified_by)
                    END AS joined_by,
               verified_roster_member_id AS roster_person_id, decided_by, staff_subject, staff_evidence, recorded_at
          FROM office_place
        UNION ALL
        SELECT business_id, member_id, version, 'representative', active,
               CASE WHEN active THEN verified_by
                    ELSE coalesce(lag(verified_by) OVER (PARTITION BY business_id, member_id ORDER BY version), verified_by)
                    END, NULL, NULL, staff_subject, staff_evidence, recorded_at
          FROM member.business_membership_version) v
  LEFT JOIN ended e USING (organization_id, member_id, version)
 ORDER BY v.organization_id, v.member_id, v.version;

INSERT INTO member.claim (claim_id, member_id, kind, registration_number, recorded_at, state, state_reason,
    organization_id, opened_on, trade_name, address, address_unit, sector, item, corporate_registration_number,
    certificate_id, power_of_attorney_id, seal_certificate_id, pnu, place_id, unresolved_reason, placed_at, unconfirmed)
SELECT c.claim_id, c.member_id, 'business', c.business_no, c.recorded_at, s.state,
       CASE WHEN s.state = 'waiting' THEN CASE d.outcome WHEN 'represented' THEN 'other_representative'
                                               -- Not decided yet: the name it is decided by was never kept.
                                               ELSE coalesce(d.outcome, 'address_unchecked') END
            WHEN s.state = 'refused' THEN CASE WHEN r.approved IS NULL THEN d.outcome ELSE 'other' END END,
       CASE WHEN s.state = 'joined' THEN b.business_id END,
       c.start_date, c.trade_name, c.address, c.address_unit,
       CASE WHEN NOT 'sectors' = ANY (c.unconfirmed) THEN c.main_sector END,
       CASE WHEN NOT 'items' = ANY (c.unconfirmed) THEN c.main_item END, c.corp_no,
       c.certificate_id, c.power_of_attorney, c.seal_certificate, p.pnu, p.place_id, p.place_unresolved_reason, p.placed_at,
       ARRAY(SELECT CASE field WHEN 'corp_no' THEN 'corporate_registration_number' ELSE field END
               FROM unnest(c.unconfirmed) AS field WHERE field NOT IN ('sectors', 'items'))
  FROM member.business_claim c
  LEFT JOIN member.business_claim_decision d USING (claim_id)
  LEFT JOIN member.business_claim_review r USING (claim_id)
  LEFT JOIN member.business_claim_place p USING (claim_id)
  LEFT JOIN member.business b ON b.business_no = c.business_no
 CROSS JOIN LATERAL (SELECT CASE WHEN r.approved THEN 'joined' WHEN NOT r.approved THEN 'refused'
                                 WHEN d.outcome = 'joined' THEN 'joined' WHEN d.outcome = 'broker_office' THEN 'refused'
                                 ELSE 'waiting' END AS state) s;

INSERT INTO member.claim_decision (claim_id, step, state, state_reason, office_sigungu_code,
    office_registration_number, matched_by, by_staff_id, note, recorded_at)
SELECT claim_id, 1, CASE outcome WHEN 'joined' THEN 'joined' WHEN 'broker_office' THEN 'refused' ELSE 'waiting' END,
       CASE outcome WHEN 'joined' THEN NULL WHEN 'represented' THEN 'other_representative' ELSE outcome END,
       office_sigungu_code, office_registration_no, matched_by, NULL, NULL, decided_at
  FROM member.business_claim_decision
UNION ALL
SELECT claim_id, 1, 'waiting', 'address_unchecked', NULL, NULL, NULL, NULL, NULL, now() FROM member.business_claim c
 WHERE NOT EXISTS (SELECT FROM member.business_claim_decision d WHERE d.claim_id = c.claim_id)
UNION ALL
SELECT claim_id, 2, CASE WHEN approved THEN 'joined' ELSE 'refused' END, CASE WHEN NOT approved THEN 'other' END,
       NULL, NULL, NULL, staff_subject, staff_evidence, reviewed_at
  FROM member.business_claim_review;

INSERT INTO member.document (document_id, member_id, kind, old_kind, source, object_key, sha256, media_type, bytes,
    recorded_at, stored_at)
SELECT certificate_id, member_id, 'business_certificate', NULL,
       CASE source WHEN 'gongzzang-import' THEN 'import' ELSE source END, object_key, sha256, media_type, bytes,
       recorded_at, recorded_at
  FROM member.business_certificate
UNION ALL
SELECT document_id, member_id, CASE WHEN known THEN document_type ELSE 'other' END,
       CASE WHEN NOT known THEN document_type END,
       CASE WHEN known THEN 'upload' ELSE 'import' END, object_key, sha256, media_type, bytes, recorded_at, recorded_at
  FROM member.broker_document
 CROSS JOIN LATERAL (SELECT document_type IN ('title_deed', 'power_of_attorney', 'seal_certificate') AS known) k;

-- How each paper was painted, and then one reading more: what was read was kept in clear or not at all, so the machine
-- reads each painted picture again and seals what it finds.
INSERT INTO member.document_reading (reading_id, document_id, done_by, by_staff_id, recorded_at, started_at,
    finished_at, pages, unread_fields, waits_for, held)
SELECT masking_id, coalesce(document_id, certificate_id), CASE WHEN staff_subject IS NULL THEN 'machine' ELSE 'staff' END,
       staff_subject, masked_at, masked_at, masked_at, pages, '{}', waits_for, held
  FROM member.paper_masking;
INSERT INTO member.document_reading (reading_id, document_id, done_by)
SELECT gen_random_uuid(), document_id, 'machine' FROM member.document;

-- ---------------------------------------------------------------------------------------------------------------------
-- What only changes its name.

-- What the tax office last said of a business, a row a time it changed.
CREATE TABLE member.nts_standing (
    organization_id uuid NOT NULL REFERENCES member.organization (organization_id),
    standing text NOT NULL CHECK (standing IN ('open', 'paused', 'closed')),
    checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, checked_at)
);
-- A number the tax office does not know (unregistered) says nothing of the business: the standing before it stands.
INSERT INTO member.nts_standing (organization_id, standing, checked_at)
SELECT business_id, CASE standing WHEN 'suspended' THEN 'paused' ELSE standing END, checked_at
  FROM member.business_standing WHERE standing <> 'unregistered';

-- An office's invite code; the newest is the one that works.
CREATE TABLE member.invite (
    organization_id uuid NOT NULL REFERENCES member.organization (organization_id),
    version integer NOT NULL CHECK (version > 0),
    code text NOT NULL UNIQUE CHECK (code ~ '^[0-9A-HJKMNP-TV-Z]{8}$'),
    made_by uuid NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, version)
);
INSERT INTO member.invite (organization_id, version, code, made_by, recorded_at)
SELECT brokerage_id, version, code, made_by, recorded_at FROM member.brokerage_invite;

-- A guess the service refused at once (a claim, an invite's code), counted against the member's day.
CREATE TABLE member.refused_attempt (
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    refused_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX refused_attempt_member ON member.refused_attempt (member_id, refused_at);
INSERT INTO member.refused_attempt (member_id, refused_at) SELECT member_id, failed_at FROM member.brokerage_claim_failure;

-- A listing's papers are member.document's from here on. A widening: the release before this one still adds its own, which
-- the old key would hold and the new one would refuse, so the new key comes with the old tables' end.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.listing_document DROP CONSTRAINT listing_document_document_id_fkey;

-- Where a listing is and the business that lists it, of each of its versions: what its title deed is compared with.
ALTER TABLE member.listing_event ADD COLUMN place_id text, ADD COLUMN business_id uuid;
UPDATE member.listing_event e SET place_id = v.place_id, business_id = v.business_id
  FROM listing.listing_version v WHERE v.listing_id::text = e.listing_id AND v.version = e.version;
-- The import's version events say it too: as before, but for business_id.
CREATE OR REPLACE FUNCTION listing.old_listing_gets_its_owner(old_listing uuid, owner uuid, brokerage uuid, business uuid)
RETURNS text
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    newest listing.listing_current;
BEGIN
    SELECT * INTO newest FROM listing.listing_current WHERE listing_id = old_listing;
    IF NOT FOUND THEN
        RETURN 'not_held';
    ELSIF newest.owner_member_id IS NOT NULL OR newest.brokerage_id IS NOT NULL OR newest.business_id IS NOT NULL THEN
        RETURN 'already_owned';
    ELSIF owner IS NULL OR NOT EXISTS (SELECT FROM member.gongzzang_import i WHERE i.member_id = owner) THEN
        RETURN 'no_member';
    ELSIF NOT EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = owner) THEN
        RETURN 'member_not_acting';
    ELSIF brokerage IS NOT NULL
          AND NOT EXISTS (SELECT FROM member.acting_brokerage o WHERE o.brokerage_id = brokerage) THEN
        RETURN 'office_not_acting';
    END IF;
    WITH appended AS (
        INSERT INTO listing.listing_version
            (listing_id, version, status, published_at, updated_at, primary_pnu, place_id, contract, attributes,
             owner_member_id, brokerage_id, business_id, written_as, action)
        VALUES (newest.listing_id, newest.version + 1, newest.status, newest.published_at, newest.updated_at,
            newest.primary_pnu, newest.place_id, newest.contract, newest.attributes, owner, brokerage, business,
            'system', 'import')
        RETURNING *
    )
    INSERT INTO listing.outbox_event (event_id, type, payload, occurred_at)
    SELECT gen_random_uuid(), 'listing.version.appended.v1', jsonb_build_object('listing_id', listing_id,
        'version', version, 'status', status, 'contract', contract, 'recorded_at', recorded_at,
        'owner_member_id', owner_member_id, 'business_id', business_id,
        'listing', jsonb_build_object('listing_id', listing_id, 'status', status,
            'version', version, 'published_at', published_at, 'updated_at', updated_at, 'primary_pnu', primary_pnu,
            'place_id', place_id) || attributes), recorded_at
    FROM appended;
    RETURN 'linked';
END;
$$;

-- ---------------------------------------------------------------------------------------------------------------------
-- What the rest reads.

CREATE INDEX real_estate_broker_office_retired ON member.real_estate_broker_office
    (sigungu_code, registration_no, retired_by_load_id DESC) WHERE retired_by_load_id IS NOT NULL;

-- Whether each organization does business now, as the outside says it: open, paused (it keeps its members, and its
-- listings wait) or closed, for good.
CREATE VIEW member.organization_standing AS
SELECT o.organization_id, o.kind, o.sigungu_code, o.registration_number, s.standing, s.said, s.name
  FROM member.organization o
 CROSS JOIN LATERAL (
    -- A business: what the tax office last said. It said open when the business joined.
    SELECT coalesce(n.standing, 'open') AS standing, n.standing AS said, c.trade_name AS name
      FROM (SELECT) one
      LEFT JOIN LATERAL (SELECT standing FROM member.nts_standing
                          WHERE organization_id = o.organization_id ORDER BY checked_at DESC LIMIT 1) n ON true
      LEFT JOIN LATERAL (SELECT trade_name FROM member.claim
                          WHERE organization_id = o.organization_id AND trade_name IS NOT NULL
                          ORDER BY recorded_at DESC LIMIT 1) c ON true
     WHERE o.kind = 'business'
    UNION ALL
    -- An office: what the roster holds of it now, or held when a cut file left its district out.
    SELECT CASE WHEN r.open THEN 'open'
                WHEN r.closed THEN 'closed'
                WHEN r.closed IS NOT NULL THEN 'paused'
                -- Two loads in a row have left it out, and it did not move to another district.
                WHEN 2 <= (SELECT count(*) FROM member.real_estate_broker_lookup_load l
                            WHERE l.completes_load AND l.id >= g.load_id)
                 AND NOT EXISTS (SELECT FROM member.real_estate_broker_office moved
                                  WHERE moved.registration_key = g.registration_key
                                    AND moved.retired_by_load_id IS NULL
                                    AND moved.status_name IS DISTINCT FROM '폐업') THEN 'closed'
                -- Left out once, moved, or never held: staff put it here on its papers.
                ELSE 'paused' END, r.said, r.name
      FROM (SELECT) one
      LEFT JOIN LATERAL (SELECT retired_by_load_id AS load_id, registration_key
                           FROM member.real_estate_broker_office
                          WHERE sigungu_code = o.sigungu_code AND registration_no = o.registration_number
                            AND retired_by_load_id IS NOT NULL
                          ORDER BY retired_by_load_id DESC LIMIT 1) g ON true
      LEFT JOIN LATERAL (
        SELECT bool_or(f.status_name IS NOT DISTINCT FROM '영업중') AS open,
               bool_and(f.status_name IS NOT DISTINCT FROM '폐업') AS closed,
               min(f.status_name) AS said, min(f.office_name) AS name
          FROM member.real_estate_broker_office f
         WHERE f.sigungu_code = o.sigungu_code AND f.registration_no = o.registration_number
           AND (f.retired_by_load_id IS NULL
                OR (f.retired_by_load_id = g.load_id
                    AND NOT EXISTS (SELECT FROM member.real_estate_broker_office back
                                     WHERE back.sigungu_code = o.sigungu_code
                                       AND back.registration_no = o.registration_number
                                       AND back.retired_by_load_id IS NULL)
                    AND EXISTS (SELECT FROM member.roster_gap p
                                 WHERE p.load_id = g.load_id AND p.sigungu_code = o.sigungu_code)))) r ON true
     WHERE o.kind = 'brokerage'
 ) s;

-- Whose place it is now: a member who has not left.
CREATE VIEW member.membership_current AS
SELECT m.* FROM member.membership m
 WHERE m.active AND NOT coalesce((SELECT v.left_at IS NOT NULL FROM member.member_version v
                                   WHERE v.member_id = m.member_id ORDER BY v.version DESC LIMIT 1), false);

-- The organizations a listing may stand for: open, with a member in it who acts.
CREATE VIEW member.organization_open AS
SELECT s.organization_id FROM member.organization_standing s
 WHERE s.standing = 'open'
   AND EXISTS (SELECT FROM member.membership m JOIN member.acting_member a USING (member_id)
                WHERE m.organization_id = s.organization_id AND m.active);

-- The listing service's view keeps its name until its own tables name an organization.
CREATE OR REPLACE VIEW member.acting_brokerage AS
SELECT m.organization_id AS brokerage_id FROM member.membership m JOIN member.acting_member a USING (member_id)
 WHERE m.active AND m.kind = 'brokerage';

-- What the roster lane is started by: an address it has not placed. It says that there is one, never whose.
CREATE FUNCTION member.address_head() RETURNS text
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = member, pg_temp AS $$
    SELECT (SELECT count(*) FROM member.claim WHERE address IS NOT NULL)
         + (SELECT count(*) FROM member.document_reading WHERE address IS NOT NULL) || ':'
        || coalesce(greatest((SELECT max(recorded_at) FROM member.claim WHERE address IS NOT NULL),
                             (SELECT max(finished_at) FROM member.document_reading WHERE address IS NOT NULL))::text, '')
$$;
REVOKE ALL ON FUNCTION member.address_head() FROM PUBLIC;

-- ---------------------------------------------------------------------------------------------------------------------
-- Everything moved, and nothing was made up.

DO $$
DECLARE
    lost text;
BEGIN
    SELECT string_agg(what, ', ') INTO lost FROM (
        SELECT 'places' AS what WHERE EXISTS (
            (SELECT organization_id, member_id, role FROM member.membership_current
             EXCEPT (SELECT brokerage_id, member_id, role FROM member.brokerage_membership_current WHERE active
                     UNION ALL SELECT business_id, member_id, 'representative' FROM member.business_membership_current WHERE active))
            UNION ALL
            ((SELECT brokerage_id, member_id, role FROM member.brokerage_membership_current WHERE active
              UNION ALL SELECT business_id, member_id, 'representative' FROM member.business_membership_current WHERE active)
             EXCEPT SELECT organization_id, member_id, role FROM member.membership_current))
        UNION ALL SELECT 'versions' WHERE (SELECT count(*) FROM member.membership_version)
            <> (SELECT count(*) FROM office_place) + (SELECT count(*) FROM member.business_membership_version)
        UNION ALL SELECT 'claims' WHERE (SELECT count(*) FROM member.claim) <> (SELECT count(*) FROM member.business_claim)
        UNION ALL SELECT 'the states of claims' WHERE EXISTS (
            SELECT FROM member.claim c JOIN LATERAL (SELECT state, state_reason FROM member.claim_decision d
                WHERE d.claim_id = c.claim_id ORDER BY step DESC LIMIT 1) d ON true
             WHERE (d.state, d.state_reason) IS DISTINCT FROM (c.state, c.state_reason))
        UNION ALL SELECT 'papers' WHERE (SELECT count(*) FROM member.document)
            <> (SELECT count(*) FROM member.business_certificate) + (SELECT count(*) FROM member.broker_document)
    ) checked;
    IF lost IS NOT NULL THEN
        RAISE EXCEPTION 'the move does not add up: %', lost;
    END IF;
END;
$$;

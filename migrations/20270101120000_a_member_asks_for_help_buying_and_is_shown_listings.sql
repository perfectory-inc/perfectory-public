-- A member asks the platform's brokerage to find them a factory, a warehouse or land; its agent takes the request and
-- sends listings, which open to that member alone. A request is one row as it stands now, and every move of it a step.

-- What a member reads before they ask: which brokerage takes the request, and its fee. A new fee, another brokerage or
-- other words on the screen is a new version, and a request keeps the one its member read. With no row no request is taken.
CREATE TABLE member.deal_notice (
    version integer PRIMARY KEY CHECK (version >= 1),
    organization_id uuid NOT NULL REFERENCES member.organization (organization_id),
    -- What the third-party terms call it: while those in force list no such recipient, no request is taken.
    recipient_id text NOT NULL,
    -- Percent of the price.
    fee_percent numeric(4, 2) NOT NULL CHECK (fee_percent > 0),
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE member.deal_request (
    request_id uuid PRIMARY KEY,
    -- What the agents call it by on the phone.
    number bigint NOT NULL UNIQUE GENERATED ALWAYS AS IDENTITY (START WITH 1001),
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    -- The number of its newest step.
    version integer NOT NULL CHECK (version >= 1),
    purpose text NOT NULL CHECK (purpose IN ('own_use', 'rental_income', 'development', 'undecided')),
    conditions jsonb NOT NULL CHECK (jsonb_typeof(conditions) = 'object'),
    status text NOT NULL CHECK (status IN ('received', 'working', 'ended')),
    end_reason text CHECK (end_reason IN
        ('traded', 'traded_elsewhere', 'withdrawn', 'unreachable', 'consent_withdrawn', 'member_left')),
    -- What its member agreed to: the notice, which names the brokerage, and the terms that let it have their contact.
    -- Another brokerage, or terms that give it more or for something else, stop it until its member agrees again.
    notice_version integer NOT NULL REFERENCES member.deal_notice (version),
    terms_id text NOT NULL REFERENCES member.consent_terms (terms_id),
    -- The staff member whose it is.
    assigned_to text CHECK (length(btrim(assigned_to)) > 0),
    next_contact_on date,
    -- When its agent last did something, or the member asked: how long it has waited.
    worked_at timestamptz NOT NULL DEFAULT now(),
    idempotency_key uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    ended_at timestamptz,
    CONSTRAINT asked_once UNIQUE (member_id, idempotency_key),
    CONSTRAINT an_ended_request_says_why_and_when
        CHECK ((status = 'ended') = (end_reason IS NOT NULL) AND (status = 'ended') = (ended_at IS NOT NULL)),
    CONSTRAINT one_worked_on_is_someones CHECK (status <> 'working' OR assigned_to IS NOT NULL)
);
CREATE INDEX deal_request_open ON member.deal_request (worked_at) WHERE status <> 'ended';

-- What happened to a request, in order: only added to, and gone with it.
CREATE TABLE member.deal_request_step (
    request_id uuid NOT NULL REFERENCES member.deal_request (request_id) ON DELETE CASCADE,
    version integer NOT NULL CHECK (version >= 1),
    step_id uuid NOT NULL UNIQUE,
    kind text NOT NULL CHECK (kind IN
        ('asked', 'changed', 'assigned', 'called', 'sent', 'unsent', 'answered', 'next_contact', 'memo', 'agreed', 'ended')),
    -- `member`, `staff:<staff id>` or `system`.
    actor text NOT NULL CHECK (actor IN ('member', 'system') OR actor LIKE 'staff:_%'),
    listing_id uuid,
    detail jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(detail) = 'object'),
    -- What the member told the agent (asked, changed), or the agent's memo, sealed with the member's key.
    words bytea,
    idempotency_key uuid,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (request_id, version),
    CONSTRAINT taken_once UNIQUE (request_id, idempotency_key),
    CONSTRAINT a_listing_is_sent_and_answered CHECK ((kind IN ('sent', 'unsent', 'answered')) = (listing_id IS NOT NULL))
);

-- Each listing sent for a request, as it stands now.
CREATE TABLE member.deal_offer (
    request_id uuid NOT NULL REFERENCES member.deal_request (request_id) ON DELETE CASCADE,
    listing_id uuid NOT NULL,
    -- False once the agent took it back.
    sent boolean NOT NULL,
    sent_at timestamptz NOT NULL,
    -- When the member last opened the request with it there.
    seen_at timestamptz,
    answer text CHECK (answer IN ('visit', 'known', 'no')),
    answered_at timestamptz,
    PRIMARY KEY (request_id, listing_id),
    CONSTRAINT an_answer_has_its_time CHECK ((answer IS NULL) = (answered_at IS NULL))
);

-- The import of the old members ends the requests of a member it made when they leave, and touches no other.
CREATE TRIGGER import_writes_only_its_members BEFORE UPDATE ON member.deal_request
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();
CREATE FUNCTION member.import_only_ends_its_members_requests() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_member_import'
       AND NOT (NEW.kind = 'ended' AND EXISTS (
           SELECT FROM member.deal_request r JOIN member.gongzzang_import i USING (member_id)
            WHERE r.request_id = NEW.request_id AND NOT i.merged)) THEN
        RAISE EXCEPTION 'the import role only ends the requests of the members it imported'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER import_only_ends_its_members_requests BEFORE INSERT ON member.deal_request_step
    FOR EACH ROW EXECUTE FUNCTION member.import_only_ends_its_members_requests();

-- The brokerage that takes requests now.
CREATE VIEW member.deal_brokerage AS
    SELECT version, organization_id, recipient_id FROM member.deal_notice ORDER BY version DESC LIMIT 1;

-- What that brokerage is given, by the third-party terms in force: none when they do not list it.
CREATE VIEW member.deal_recipient AS
SELECT b.version, b.organization_id, t.terms_id, line AS given
  FROM member.deal_brokerage b
  JOIN member.consent_terms_current t ON t.kind = 'third_party'
 CROSS JOIN LATERAL jsonb_array_elements(t.body->'recipients') line
 WHERE line->>'recipient_id' = b.recipient_id;

-- The requests whose member must agree again, and why: another brokerage takes requests now, or its line of the terms in
-- force is none its member agreed to. The same recipient, purpose and period with no item more is what they agreed to;
-- the rest of the terms does not matter.
CREATE VIEW member.deal_again AS
SELECT r.request_id,
       CASE WHEN n.organization_id = b.organization_id THEN 'terms_changed' ELSE 'brokerage_changed' END AS why
  FROM member.deal_request r
  JOIN member.deal_notice n ON n.version = r.notice_version
 CROSS JOIN member.deal_brokerage b
 WHERE n.organization_id <> b.organization_id
    OR NOT EXISTS (
        SELECT FROM member.deal_recipient now
          JOIN member.consent_answer g ON g.member_id = r.member_id AND g.given
          JOIN member.consent_terms t ON t.terms_id = g.terms_id AND t.kind = 'third_party'
         CROSS JOIN LATERAL jsonb_array_elements(t.body->'recipients') agreed
         WHERE agreed - 'items' = now.given - 'items' AND (agreed->'items') @> (now.given->'items'));

-- The listings that brokerage may send a member, while they are out (the listing service's visible::OUT, of those that
-- are an organization's): its own however hidden, and one its owner lists themselves unless it is private.
CREATE VIEW listing.offer AS
SELECT l.listing_id,
       CASE WHEN l.organization_id = b.organization_id THEN 'platform_brokerage' ELSE 'direct' END AS handled_by,
       l.visibility, l.pnu, l.address, l.filterable->>'category' AS category, l.filterable->>'deal_type' AS deal_type,
       l.price_krw, l.area_m2, l.floor_area_m2,
       -- The edge serves the photos of a public listing alone.
       CASE WHEN l.visibility = 'public' THEN l.body #>> '{photos,0}' END AS photo
  FROM listing.listing l
  JOIN member.organization_open o USING (organization_id)
 CROSS JOIN member.deal_brokerage b
 WHERE l.publication = 'published'
   AND (l.organization_id = b.organization_id
        OR (l.organization_kind = 'business' AND l.visibility IN ('public', 'verified_business')));

-- Who may open a listing its own rule keeps from them: the member it was sent to while their request is open, and the
-- brokers of the brokerage that sends it.
CREATE VIEW member.shown_listing AS
    SELECT r.member_id, f.listing_id
      FROM member.deal_request r
      JOIN member.deal_offer s USING (request_id)
      JOIN listing.offer f USING (listing_id)
     WHERE r.status <> 'ended' AND s.sent
    UNION ALL
    SELECT m.member_id, f.listing_id
      FROM listing.offer f
     CROSS JOIN member.deal_brokerage b
      JOIN member.membership_current m ON m.organization_id = b.organization_id AND m.role IN ('representative', 'broker');

-- A business is a person or a corporation, and its workplaces are each a 사업자등록번호 of it: an organization of kind
-- business is the whole business, whatever numbers it has. No organization_id changes, so what a listing, a request, a
-- conversation or a notification names stays.
--
-- The release before this one still runs while this is applied, and keeps finding a business by
-- organization.registration_number and writing nts_standing. Both leave in the next deploy.

-- What a corporation is known by. Only one the tax office confirmed is written, once, and one corporation is one business.
ALTER TABLE member.organization
    ADD COLUMN corporate_registration_number text
        CONSTRAINT only_a_business_is_a_corporation
        CHECK (corporate_registration_number IS NULL OR (kind = 'business' AND corporate_registration_number ~ '^[0-9]{13}$'));
CREATE UNIQUE INDEX organization_corporation ON member.organization (corporate_registration_number);
CREATE FUNCTION member.a_corporations_number_stays() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    RAISE EXCEPTION 'a corporation''s number is written once' USING ERRCODE = 'integrity_constraint_violation';
END;
$$;
CREATE TRIGGER a_corporations_number_stays BEFORE UPDATE ON member.organization FOR EACH ROW
    WHEN (OLD.corporate_registration_number IS NOT NULL
          AND NEW.corporate_registration_number IS DISTINCT FROM OLD.corporate_registration_number)
    EXECUTE FUNCTION member.a_corporations_number_stays();

CREATE TABLE member.workplace (
    -- One number is one business's.
    registration_number text PRIMARY KEY CHECK (registration_number ~ '^[0-9]{10}$'),
    organization_id uuid NOT NULL,
    -- A broker office has none.
    kind text NOT NULL GENERATED ALWAYS AS ('business') STORED,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (organization_id, kind) REFERENCES member.organization (organization_id, kind)
);
CREATE INDEX workplace_organization ON member.workplace (organization_id);

-- What the tax office last said of a workplace, a row a time it changed. A merged one was closed into its head office's
-- number, and its business goes on (단위과세).
CREATE TABLE member.workplace_standing (
    registration_number text NOT NULL REFERENCES member.workplace (registration_number),
    standing text NOT NULL CHECK (standing IN ('open', 'paused', 'closed', 'merged')),
    checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (registration_number, checked_at)
);

INSERT INTO member.workplace (registration_number, organization_id, recorded_at)
SELECT registration_number, organization_id, recorded_at FROM member.organization WHERE kind = 'business';
INSERT INTO member.workplace_standing (registration_number, standing, checked_at)
SELECT o.registration_number, n.standing, n.checked_at
  FROM member.nts_standing n JOIN member.organization o USING (organization_id);
-- The number of whoever joined on one the tax office confirmed, for a corporation's 사업자등록번호 (its middle digits).
-- Two businesses of one corporation stay two: the first has the number.
UPDATE member.organization o SET corporate_registration_number = c.number
  FROM (SELECT DISTINCT ON (number) number, organization_id
          FROM (SELECT DISTINCT ON (organization_id) organization_id, corporate_registration_number AS number, recorded_at
                  FROM member.claim
                 WHERE state = 'joined' AND kind = 'business' AND corporate_registration_number IS NOT NULL
                   AND NOT 'corporate_registration_number' = ANY (unconfirmed)
                   AND substr(registration_number, 4, 2) BETWEEN '81' AND '88'
                 ORDER BY organization_id, recorded_at DESC) newest
         ORDER BY number, recorded_at) c
 WHERE o.organization_id = c.organization_id;

-- A business is made with the workplace it began at, also by the release before this one: this leaves in the next deploy.
CREATE FUNCTION member.a_business_begins_at_a_workplace() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, member, pg_temp AS $$
BEGIN
    INSERT INTO member.workplace (registration_number, organization_id)
    VALUES (NEW.registration_number, NEW.organization_id) ON CONFLICT DO NOTHING;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_business_begins_at_a_workplace() FROM PUBLIC;
CREATE TRIGGER a_business_begins_at_a_workplace AFTER INSERT ON member.organization FOR EACH ROW
    WHEN (NEW.kind = 'business') EXECUTE FUNCTION member.a_business_begins_at_a_workplace();

-- A workplace as it is now: what the tax office last said (open when nothing yet: it said so as the workplace was
-- claimed), and the trade name of the newest claim that joined by it.
CREATE VIEW member.workplace_current AS
SELECT w.registration_number, w.organization_id, w.recorded_at, coalesce(n.standing, 'open') AS standing, c.trade_name
  FROM member.workplace w
  LEFT JOIN LATERAL (SELECT standing FROM member.workplace_standing
                      WHERE registration_number = w.registration_number ORDER BY checked_at DESC LIMIT 1) n ON true
  LEFT JOIN LATERAL (SELECT trade_name FROM member.claim
                      WHERE organization_id = w.organization_id AND registration_number = w.registration_number
                        AND trade_name IS NOT NULL
                      ORDER BY recorded_at DESC LIMIT 1) c ON true;

CREATE OR REPLACE VIEW member.organization_standing AS
SELECT o.organization_id, o.kind, o.sigungu_code, o.registration_number, s.standing, s.said, s.name,
       o.corporate_registration_number
  FROM member.organization o
 CROSS JOIN LATERAL (
    -- A business is open while a workplace of it is, and closed only once every one is that did not merge into another.
    SELECT CASE WHEN coalesce(bool_or(w.standing = 'open'), true) THEN 'open'
                WHEN bool_or(w.standing = 'paused') THEN 'paused'
                WHEN bool_or(w.standing = 'closed') THEN 'closed'
                -- Each merged into a number nobody claimed yet.
                ELSE 'open' END AS standing, min(w.standing) AS said,
           -- An open head office's trade name, else that of the workplace it began at.
           (array_agg(w.trade_name ORDER BY
                (w.standing = 'open' AND substr(w.registration_number, 4, 2) IN ('81', '86', '87', '88')) DESC,
                w.recorded_at, w.registration_number) FILTER (WHERE w.trade_name IS NOT NULL))[1] AS name
      FROM member.workplace_current w
     WHERE w.organization_id = o.organization_id
    HAVING o.kind = 'business'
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

-- A claim that joined may wait for staff again, its member still in the business: the head office's 대표 came, and the tax
-- office does not hold this member as one.
-- squawk-ignore ban-drop-constraint -- the release before this one writes nothing the new one refuses
ALTER TABLE member.claim DROP CONSTRAINT a_joined_claim_names_where,
    ADD CONSTRAINT a_claim_names_where_its_member_is CHECK (CASE state
        WHEN 'joined' THEN organization_id IS NOT NULL WHEN 'waiting' THEN true ELSE organization_id IS NULL END) NOT VALID;

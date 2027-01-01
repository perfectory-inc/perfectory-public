-- Whether an organization does business now is in its own row, for every listing and conversation asks it: what the
-- roster or the tax office says of it, by what name, and from when a member who may take charge of a listing acts in
-- it: an office where only a 중개보조원 is has no one to answer for one. It is written in the transaction that changes what
-- it is counted from, by the one count below, and by no one else. An organization is open while
-- `standing = 'open' AND acting_from <= now()`: a suspension that ends by itself needs no one to write its end.
SET LOCAL lock_timeout = '10s';

ALTER TABLE member.organization
    ADD COLUMN standing text NOT NULL DEFAULT 'paused' CHECK (standing IN ('open', 'paused', 'closed')),
    ADD COLUMN said text,
    ADD COLUMN name text,
    -- The earliest time a member who may take charge in it and has not left is free to act; none when it has none.
    ADD COLUMN acting_from timestamptz;

-- From when a member who may take charge (`member.duties`) and has not left acts in each organization. Asked of one, it
-- reads that one's places alone.
CREATE VIEW member.organization_acting AS
SELECT o.organization_id,
       (SELECT min(coalesce(p.suspended_until, '-infinity'))
          FROM member.membership m JOIN member.member p USING (member_id)
         WHERE m.organization_id = o.organization_id AND m.active AND p.version IS NOT NULL AND p.left_at IS NULL
           AND 'take_charge' = ANY (member.duties(m.kind, m.role)))
           AS acting_from
  FROM member.organization o;

-- Counts `changed` again and writes those that came out otherwise. Only this reads the two views it counts by.
CREATE FUNCTION member.keep_standing(changed uuid[]) RETURNS void
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    -- Before any row: a whole roster (below) holds the table and then wants the rows.
    LOCK TABLE member.organization IN ROW EXCLUSIVE MODE;
    -- Whoever changes another thing the same organization is counted from waits here, and then counts both.
    PERFORM FROM member.organization WHERE organization_id = ANY (changed) ORDER BY organization_id FOR NO KEY UPDATE;
    UPDATE member.organization o
       SET standing = s.standing, said = s.said, name = s.name, acting_from = a.acting_from
      FROM member.organization_standing s JOIN member.organization_acting a USING (organization_id)
     WHERE o.organization_id = ANY (changed) AND s.organization_id = o.organization_id
       AND (o.standing, o.said, o.name, o.acting_from) IS DISTINCT FROM (s.standing, s.said, s.name, a.acting_from);
END;
$$;

-- An organization that is new, or whose workplaces, claims (they hold its trade names) or places change.
CREATE FUNCTION member.an_organization_stands_as_its_rows_say() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    IF TG_TABLE_NAME = 'membership' THEN
        -- A suspension written meanwhile is waited for, or waits and then finds this place.
        PERFORM FROM member.member WHERE member_id = NEW.member_id FOR SHARE;
    END IF;
    PERFORM member.keep_standing(ARRAY[OLD.organization_id, NEW.organization_id]);
    RETURN NULL;
END;
$$;
CREATE TRIGGER a_new_organization_stands AFTER INSERT ON member.organization
    FOR EACH ROW EXECUTE FUNCTION member.an_organization_stands_as_its_rows_say();
CREATE TRIGGER an_organization_stands_as_its_workplaces_do AFTER INSERT OR UPDATE OR DELETE ON member.workplace
    FOR EACH ROW EXECUTE FUNCTION member.an_organization_stands_as_its_rows_say();
CREATE TRIGGER an_organization_is_named_by_its_claims
    AFTER INSERT OR UPDATE OF organization_id, registration_number, trade_name OR DELETE ON member.claim
    FOR EACH ROW EXECUTE FUNCTION member.an_organization_stands_as_its_rows_say();
CREATE TRIGGER an_organization_acts_by_its_places AFTER INSERT OR UPDATE OR DELETE ON member.membership
    FOR EACH ROW EXECUTE FUNCTION member.an_organization_stands_as_its_rows_say();

-- The tax office's answer about a workplace.
CREATE FUNCTION member.an_organization_stands_as_the_tax_office_says() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    PERFORM member.keep_standing(ARRAY(SELECT organization_id FROM member.workplace
                                        WHERE registration_number IN (OLD.registration_number, NEW.registration_number)));
    RETURN NULL;
END;
$$;
CREATE TRIGGER an_organization_stands_as_the_tax_office_says AFTER INSERT OR UPDATE OR DELETE ON member.workplace_standing
    FOR EACH ROW EXECUTE FUNCTION member.an_organization_stands_as_the_tax_office_says();

-- A member who joins, leaves, returns, or is suspended or let back.
CREATE FUNCTION member.an_organization_acts_while_its_members_do() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    PERFORM member.keep_standing(ARRAY(SELECT organization_id FROM member.membership
                                        WHERE member_id = NEW.member_id AND active));
    RETURN NULL;
END;
$$;
CREATE TRIGGER an_organization_acts_while_its_members_do AFTER UPDATE ON member.member
    FOR EACH ROW WHEN ((OLD.version IS NULL, OLD.left_at, OLD.suspended_until)
                       IS DISTINCT FROM (NEW.version IS NULL, NEW.left_at, NEW.suspended_until))
    EXECUTE FUNCTION member.an_organization_acts_while_its_members_do();

CREATE INDEX real_estate_broker_office_retired_registration ON member.real_estate_broker_office (registration_key)
    WHERE retired_by_load_id IS NOT NULL;

-- A row of the roster written or retired: the office it is of, and one that held its registration in another district.
-- It is counted at the end of the transaction, and with the whole roster's lock (below) from the start: who holds the
-- lesser one and then wants that waits for who waits for a row of theirs.
CREATE FUNCTION member.an_office_stands_as_its_roster_rows_say() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
DECLARE
    changed uuid[] := ARRAY(
        SELECT organization_id FROM member.organization
         WHERE kind = 'brokerage' AND (sigungu_code, registration_number) = (NEW.sigungu_code, NEW.registration_no)
        UNION
        SELECT o.organization_id FROM member.real_estate_broker_office was
          JOIN member.organization o ON o.kind = 'brokerage' AND o.sigungu_code = was.sigungu_code
           AND o.registration_number = was.registration_no
         WHERE was.registration_key = NEW.registration_key AND was.retired_by_load_id IS NOT NULL);
BEGIN
    IF changed <> '{}' THEN
        LOCK TABLE member.organization IN SHARE ROW EXCLUSIVE MODE;
        PERFORM member.keep_standing(changed);
    END IF;
    RETURN NULL;
END;
$$;
CREATE CONSTRAINT TRIGGER an_office_stands_as_its_roster_rows_say
    AFTER INSERT OR UPDATE OF retired_by_load_id ON member.real_estate_broker_office
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION member.an_office_stands_as_its_roster_rows_say();

-- The roster, once a whole file of it is read. An office the second file in a row leaves out is closed though no row of
-- it changes, so every office here is counted, at the end of the transaction: the districts a cut file left out are
-- written after the load says it is complete. A load of several batches commits each: the offices of all of them are
-- counted with the last.
CREATE FUNCTION member.offices_stand_as_the_roster_says() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    -- An office made meanwhile was counted by the roster before this one: it is waited for, and counted again.
    LOCK TABLE member.organization IN SHARE ROW EXCLUSIVE MODE;
    PERFORM member.keep_standing(ARRAY(SELECT organization_id FROM member.organization WHERE kind = 'brokerage'));
    RETURN NULL;
END;
$$;
CREATE CONSTRAINT TRIGGER offices_stand_as_the_roster_says AFTER INSERT ON member.real_estate_broker_lookup_load
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (NEW.completes_load)
    EXECUTE FUNCTION member.offices_stand_as_the_roster_says();

REVOKE ALL ON FUNCTION member.keep_standing(uuid[]), member.an_organization_stands_as_its_rows_say(),
    member.an_organization_stands_as_the_tax_office_says(), member.an_organization_acts_while_its_members_do(),
    member.an_office_stands_as_its_roster_rows_say(), member.offices_stand_as_the_roster_says() FROM PUBLIC;

SELECT member.keep_standing(ARRAY(SELECT organization_id FROM member.organization));

CREATE OR REPLACE VIEW member.organization_open AS
SELECT organization_id FROM member.organization WHERE standing = 'open' AND acting_from <= now();

CREATE OR REPLACE VIEW member.organization_ending AS
SELECT o.organization_id, o.standing = 'closed' AS closed,
       CASE WHEN NOT coalesce(seats.taken, false) THEN greatest(o.recorded_at, seats.left_last) END AS empty_since
  FROM member.organization o
 CROSS JOIN LATERAL (
    SELECT bool_or(m.active AND p.left_at IS NULL) AS taken,
           max(least(CASE WHEN NOT m.active THEN v.recorded_at END, p.left_at)) AS left_last
      FROM member.membership m
      JOIN member.membership_version v USING (organization_id, member_id, version)
      JOIN member.member p USING (member_id)
     WHERE m.organization_id = o.organization_id) seats;

-- ---------------------------------------------------------------------------------------------------------------------
-- A roster office is found by its 대표's name and by its building without reading the whole roster.

-- The names in a 대표 cell, each without its spaces.
CREATE FUNCTION member.names_in(cell text) RETURNS text[] LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN regexp_split_to_array(regexp_replace(coalesce(cell, ''), '\s', '', 'g'), '[,·/]');
CREATE INDEX real_estate_broker_office_current_representative ON member.real_estate_broker_office
    USING gin (member.names_in(representative_name)) WHERE retired_by_load_id IS NULL;
CREATE INDEX real_estate_broker_office_current_place ON member.real_estate_broker_office (place_id)
    WHERE retired_by_load_id IS NULL;

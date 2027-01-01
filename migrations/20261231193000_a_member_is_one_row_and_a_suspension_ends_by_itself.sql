-- What a member is now is their row of member.member, kept by the triggers below from the histories and written by no
-- one else. A suspension has the day it ends and the rule it was for: a read asks whether that day is past, so nothing
-- runs to lift one.
ALTER TABLE member.member_suspension
    -- Until when ('infinity': with no end), and which rule of the terms (제11조) they broke; none of a lifting.
    ADD COLUMN suspended_until timestamptz,
    ADD COLUMN rule text,
    ADD CONSTRAINT a_lifting_has_no_end_and_no_rule
        CHECK (suspended OR (suspended_until IS NULL AND rule IS NULL)) NOT VALID;

ALTER TABLE member.member
    ADD COLUMN version integer,
    ADD COLUMN kind text,
    ADD COLUMN contact_id uuid,
    ADD COLUMN left_at timestamptz,
    ADD COLUMN suspended_until timestamptz,
    ADD COLUMN suspension_rule text;

CREATE FUNCTION member.a_member_is_their_newest_version() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    UPDATE member.member
       SET version = NEW.version, kind = NEW.kind, contact_id = NEW.contact_id, left_at = NEW.left_at
     WHERE member_id = NEW.member_id AND (version IS NULL OR version < NEW.version);
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_member_is_their_newest_version() FROM PUBLIC;
CREATE TRIGGER a_member_is_their_newest_version AFTER INSERT ON member.member_version
    FOR EACH ROW EXECUTE FUNCTION member.a_member_is_their_newest_version();

-- Of the newest decision there is: none once the erasure deleted them.
CREATE FUNCTION member.a_member_is_suspended_as_last_decided() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
DECLARE
    decided uuid := coalesce(NEW.member_id, OLD.member_id);
    newest member.member_suspension;
BEGIN
    SELECT * INTO newest FROM member.member_suspension WHERE member_id = decided ORDER BY version DESC LIMIT 1;
    UPDATE member.member
       -- The release before this one gave no end: it has none.
       SET suspended_until = CASE WHEN newest.suspended THEN coalesce(newest.suspended_until, 'infinity') END,
           suspension_rule = newest.rule
     WHERE member_id = decided;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_member_is_suspended_as_last_decided() FROM PUBLIC;
CREATE TRIGGER a_member_is_suspended_as_last_decided AFTER INSERT OR DELETE ON member.member_suspension
    FOR EACH ROW EXECUTE FUNCTION member.a_member_is_suspended_as_last_decided();

UPDATE member.member m
   SET version = v.version, kind = v.kind, contact_id = v.contact_id, left_at = v.left_at,
       suspended_until = (SELECT CASE WHEN s.suspended THEN 'infinity'::timestamptz END
                            FROM member.member_suspension s
                           WHERE s.member_id = m.member_id ORDER BY s.version DESC LIMIT 1)
  FROM member.member_current v WHERE v.member_id = m.member_id;

CREATE OR REPLACE VIEW member.acting_member AS
SELECT member_id, zitadel_sub, recorded_at AS joined_at, kind, contact_id
  FROM member.member
 WHERE version IS NOT NULL AND left_at IS NULL AND (suspended_until IS NULL OR suspended_until <= now());

-- Who left while suspended is known when they join again (rejoin_check, config/privacy-retention.contract.json): the
-- member they become is suspended as they were, to the same day.
ALTER TABLE member.left_identity
    ADD COLUMN suspended_until timestamptz,
    ADD COLUMN suspension_rule text;

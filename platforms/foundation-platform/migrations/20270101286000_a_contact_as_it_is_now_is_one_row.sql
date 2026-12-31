-- What a contact is now is its row of member.contact, as a member's is their row of member.member and a place's of
-- member.membership: written from the history by the trigger below in the transaction that adds to it, by no one else,
-- and gone with it. The release before this one reads the newest rows of the histories by member.member_current and
-- member.contact_current, which go with the next.
SET LOCAL lock_timeout = '10s';

CREATE TABLE member.contact (
    contact_id uuid PRIMARY KEY,
    version integer NOT NULL,
    member_id uuid,
    -- Sealed, as in the history, and found by their keyed hashes.
    name bytea,
    email bytea,
    phone bytea,
    phone_lookup bytea,
    email_lookup bytea,
    -- Whether the import wrote it. Else it is the member's own.
    by_import boolean NOT NULL,
    recorded_at timestamptz NOT NULL,
    -- It goes with its history.
    FOREIGN KEY (contact_id, version) REFERENCES member.contact_version (contact_id, version) ON DELETE CASCADE
);
CREATE INDEX contact_phone_lookup ON member.contact (phone_lookup) WHERE phone_lookup IS NOT NULL;
CREATE INDEX contact_email_lookup ON member.contact (email_lookup) WHERE email_lookup IS NOT NULL;

CREATE FUNCTION member.a_contact_is_its_newest_version() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    INSERT INTO member.contact AS now
        (contact_id, version, member_id, name, email, phone, phone_lookup, email_lookup, by_import, recorded_at)
    VALUES (NEW.contact_id, NEW.version, NEW.member_id, NEW.name, NEW.email, NEW.phone, NEW.phone_lookup,
            NEW.email_lookup, NEW.by_import, NEW.recorded_at)
    ON CONFLICT (contact_id) DO UPDATE
       SET version = excluded.version, member_id = excluded.member_id, name = excluded.name, email = excluded.email,
           phone = excluded.phone, phone_lookup = excluded.phone_lookup, email_lookup = excluded.email_lookup,
           by_import = excluded.by_import, recorded_at = excluded.recorded_at
     WHERE now.version < excluded.version;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_contact_is_its_newest_version() FROM PUBLIC;
CREATE TRIGGER a_contact_is_its_newest_version AFTER INSERT ON member.contact_version
    FOR EACH ROW EXECUTE FUNCTION member.a_contact_is_its_newest_version();

INSERT INTO member.contact
    (contact_id, version, member_id, name, email, phone, phone_lookup, email_lookup, by_import, recorded_at)
SELECT contact_id, version, member_id, name, email, phone, phone_lookup, email_lookup, by_import, recorded_at
  FROM member.contact_current;

-- A member's e-mail follows the contact as it is now, from there and not from its history.
CREATE OR REPLACE FUNCTION member.a_member_is_found_by_their_contacts_email() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    UPDATE member.member SET sign_in_email = CASE WHEN TG_OP <> 'DELETE' THEN NEW.email_lookup END
     WHERE member_id = coalesce(NEW.member_id, OLD.member_id) AND contact_id = coalesce(NEW.contact_id, OLD.contact_id);
    RETURN NULL;
END;
$$;
-- squawk-ignore ban-drop-trigger -- it is made again on the next line, in this transaction
DROP TRIGGER a_member_is_found_by_their_contacts_email ON member.contact_version;
CREATE TRIGGER a_member_is_found_by_their_contacts_email AFTER INSERT OR UPDATE OR DELETE ON member.contact
    FOR EACH ROW EXECUTE FUNCTION member.a_member_is_found_by_their_contacts_email();

CREATE OR REPLACE FUNCTION member.a_member_is_their_newest_version() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    UPDATE member.member
       SET version = NEW.version, kind = NEW.kind, contact_id = NEW.contact_id, left_at = NEW.left_at,
           sign_in_email = (SELECT email_lookup FROM member.contact WHERE contact_id = NEW.contact_id)
     WHERE member_id = NEW.member_id AND (version IS NULL OR version < NEW.version);
    RETURN NULL;
END;
$$;

CREATE OR REPLACE FUNCTION member.canary_contact()
    RETURNS TABLE (member_id uuid, contact_id uuid, name bytea, email bytea, phone bytea)
    LANGUAGE sql STABLE SECURITY DEFINER
    SET search_path = pg_catalog, pg_temp
    AS $$
        SELECT m.member_id, c.contact_id, c.name, c.email, c.phone
        FROM member.member m JOIN member.contact c ON c.contact_id = m.contact_id
        WHERE m.member_id = member.canary_id()
    $$;

-- Whose place it is now: a member who has not left.
CREATE OR REPLACE VIEW member.membership_current AS
SELECT m.* FROM member.membership m
 WHERE m.active AND NOT EXISTS (SELECT FROM member.member v WHERE v.member_id = m.member_id AND v.left_at IS NOT NULL);

-- The pages the machine read in a day are counted for each paper that waits.
CREATE INDEX document_reading_read ON member.document_reading (finished_at) WHERE done_by = 'machine' AND NOT held;

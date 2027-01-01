-- An e-mail is the member's who set it, or whom the old Gongzzang held it for, and no other's: what their current
-- contact's e-mail is found by is on their row, once, and staff and a sign-in find them by it. It stays theirs while
-- they may come back, and goes with their contact when they are erased. No contact has one before this release.
ALTER TABLE member.member ADD COLUMN sign_in_email bytea;
-- squawk-ignore require-concurrent-index-creation
CREATE UNIQUE INDEX member_sign_in_email ON member.member (sign_in_email);

CREATE OR REPLACE FUNCTION member.a_member_is_their_newest_version() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
BEGIN
    UPDATE member.member
       SET version = NEW.version, kind = NEW.kind, contact_id = NEW.contact_id, left_at = NEW.left_at,
           sign_in_email = (SELECT email_lookup FROM member.contact_current WHERE contact_id = NEW.contact_id)
     WHERE member_id = NEW.member_id AND (version IS NULL OR version < NEW.version);
    RETURN NULL;
END;
$$;

CREATE FUNCTION member.a_member_is_found_by_their_contacts_email() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = member, pg_temp AS $$
DECLARE
    changed uuid := coalesce(NEW.contact_id, OLD.contact_id);
BEGIN
    UPDATE member.member
       SET sign_in_email = (SELECT email_lookup FROM member.contact_current WHERE contact_id = changed)
     WHERE contact_id = changed;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION member.a_member_is_found_by_their_contacts_email() FROM PUBLIC;
CREATE TRIGGER a_member_is_found_by_their_contacts_email AFTER INSERT OR DELETE ON member.contact_version
    FOR EACH ROW EXECUTE FUNCTION member.a_member_is_found_by_their_contacts_email();

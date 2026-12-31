-- What a member and a contact are now is read from member.member and member.contact (20270101286000). No release has read
-- the newest version out of their histories since, nor looked one up there by a hash.
SET LOCAL lock_timeout = '10s';

-- squawk-ignore ban-drop-view -- as above
DROP VIEW member.member_current, member.contact_current;
DROP INDEX member.contact_version_phone_lookup, member.contact_version_email_lookup;

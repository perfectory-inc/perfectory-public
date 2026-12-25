-- Staff find a member by their e-mail as by their phone: by its keyed hash, for the e-mail itself is sealed. A contact
-- written before this one has none until it is written again.
ALTER TABLE member.contact_version ADD COLUMN email_lookup bytea;

CREATE OR REPLACE VIEW member.contact_current AS
SELECT DISTINCT ON (contact_id) *
FROM member.contact_version
ORDER BY contact_id, version DESC;

-- squawk-ignore require-concurrent-index-creation
CREATE INDEX contact_version_email_lookup ON member.contact_version (email_lookup) WHERE email_lookup IS NOT NULL;

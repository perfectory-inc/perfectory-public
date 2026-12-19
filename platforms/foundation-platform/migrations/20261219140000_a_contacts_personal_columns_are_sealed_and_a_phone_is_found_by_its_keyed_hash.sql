-- A contact's name, email and phone are sealed by the member service with a KMS key before they are written (root
-- ADR-0664 §4): the columns hold KMS ciphertext, which only the service's role can open, and a phone is found by
-- phone_lookup, its HMAC under another KMS key. No plaintext column is converted: the store had no real person in it
-- before this (the old members' import comes after), and a stored plaintext value stops the migration rather than
-- being dropped.
DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM member.contact_version WHERE name IS NOT NULL OR email IS NOT NULL OR phone IS NOT NULL
    ) THEN
        RAISE EXCEPTION 'member.contact_version holds plaintext contact values; seal them before this migration';
    END IF;
END
$$;

DROP VIEW member.contact_current;

ALTER TABLE member.contact_version
    ALTER COLUMN name TYPE bytea USING NULL,
    ALTER COLUMN email TYPE bytea USING NULL,
    ALTER COLUMN phone TYPE bytea USING NULL,
    ADD COLUMN phone_lookup bytea CHECK ((phone_lookup IS NULL) = (phone IS NULL));

CREATE VIEW member.contact_current AS
SELECT DISTINCT ON (contact_id) *
FROM member.contact_version
ORDER BY contact_id, version DESC;

CREATE INDEX contact_version_phone_lookup ON member.contact_version (phone_lookup) WHERE phone_lookup IS NOT NULL;

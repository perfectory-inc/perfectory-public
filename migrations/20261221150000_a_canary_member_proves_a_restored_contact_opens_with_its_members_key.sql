-- The canary member (aws-platform.contract.json member_api.canary, coordinator 2026-12-20): one synthetic member the
-- member service makes at its start, whose contact the monthly restore check opens with the member's key from the key
-- bucket, so a restored database is proven readable without anyone reading a real member's contact. Its id is fixed
-- here and in the contract (orchestration/tests/test_member_keys.py holds the two equal); every read over many members
-- (the third-party recipients, notifications) and the erasure leave it out by member.canary_id().
CREATE FUNCTION member.canary_id() RETURNS uuid
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$ SELECT '019b3c00-0000-7000-8000-00000000ca9a'::uuid $$;

-- The canary's sealed contact and nothing else: the restore check's login reads this, never the table.
CREATE FUNCTION member.canary_contact()
    RETURNS TABLE (member_id uuid, contact_id uuid, name bytea, email bytea, phone bytea)
    LANGUAGE sql STABLE SECURITY DEFINER
    SET search_path = pg_catalog, pg_temp
    AS $$
        SELECT v.member_id, c.contact_id, c.name, c.email, c.phone
        FROM member.member_current v JOIN member.contact_current c ON c.contact_id = v.contact_id
        WHERE v.member_id = member.canary_id()
    $$;
REVOKE EXECUTE ON FUNCTION member.canary_contact() FROM PUBLIC;

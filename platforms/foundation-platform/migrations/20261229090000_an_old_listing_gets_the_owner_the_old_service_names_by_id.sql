-- The old Gongzzang members' last import (one-off: 옛 공짱 회원 이전 완료) also gives the old listings, stored with no
-- owner, the member and office their old ids name (foundation-member-api import_listings.rs). Nothing is matched by a
-- name or a phone. This function, member.gongzzang_import.merged and the import's grants leave with the import's code.

-- One person with several old accounts is one member: the accounts not made into it are kept too, marked `merged`, so
-- what they wrote finds its member. A merged row is neither the member's own account nor a right to write them, and
-- goes when the member is erased.
ALTER TABLE member.gongzzang_import ADD COLUMN merged boolean NOT NULL DEFAULT false;
CREATE UNIQUE INDEX gongzzang_import_one_account_a_member ON member.gongzzang_import (member_id) WHERE NOT merged;
-- squawk-ignore ban-drop-constraint -- the partial index above keeps it for the rows the release before reads and writes
ALTER TABLE member.gongzzang_import DROP CONSTRAINT gongzzang_import_member_id_key;
CREATE INDEX gongzzang_import_member ON member.gongzzang_import (member_id);

-- An account is bound to the member the import makes for it, or, merged, to one verified by their CI who has not left.
CREATE OR REPLACE FUNCTION member.import_binds_only_a_new_member() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF NEW.merged THEN
        IF NOT EXISTS (SELECT FROM member.identity_verification WHERE member_id = NEW.member_id)
           OR (SELECT left_at IS NOT NULL FROM member.member_version WHERE member_id = NEW.member_id
               ORDER BY version DESC LIMIT 1) THEN
            RAISE EXCEPTION 'an old account merges only into a verified member who has not left'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
    ELSIF EXISTS (SELECT FROM member.member_version WHERE member_id = NEW.member_id)
       OR EXISTS (SELECT FROM member.contact_version WHERE member_id = NEW.member_id) THEN
        RAISE EXCEPTION 'an old user is bound only to the member the import makes for it'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION member.import_writes_only_its_members() RETURNS trigger
LANGUAGE plpgsql SET search_path = member, pg_temp AS $$
BEGIN
    IF session_user = 'foundation_member_import' THEN
        IF NOT EXISTS (SELECT FROM member.gongzzang_import WHERE member_id = NEW.member_id AND NOT merged) THEN
            RAISE EXCEPTION 'the import role writes only the members it imported'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
        IF (SELECT left_at IS NOT NULL FROM member.member_version WHERE member_id = NEW.member_id
            ORDER BY version DESC LIMIT 1) THEN
            RAISE EXCEPTION 'the import role writes nothing of a member who left'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
    END IF;
    RETURN NEW;
END;
$$;

-- Appends the listing's next version, the same but for its owner (and office or business), with its event; or says why
-- not. Only a listing no one holds, and only for a member of the import. The views the public read asks who may act
-- (foundation-listing-api `shown`) are asked first, so a listing shown now is shown after.
CREATE FUNCTION listing.old_listing_gets_its_owner(old_listing uuid, owner uuid, brokerage uuid, business uuid)
RETURNS text
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, listing, pg_temp AS $$
DECLARE
    newest listing.listing_current;
BEGIN
    SELECT * INTO newest FROM listing.listing_current WHERE listing_id = old_listing;
    IF NOT FOUND THEN
        RETURN 'not_held';
    ELSIF newest.owner_member_id IS NOT NULL OR newest.brokerage_id IS NOT NULL OR newest.business_id IS NOT NULL THEN
        RETURN 'already_owned';
    ELSIF owner IS NULL OR NOT EXISTS (SELECT FROM member.gongzzang_import i WHERE i.member_id = owner) THEN
        RETURN 'no_member';
    ELSIF NOT EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = owner) THEN
        RETURN 'member_not_acting';
    ELSIF brokerage IS NOT NULL
          AND NOT EXISTS (SELECT FROM member.acting_brokerage o WHERE o.brokerage_id = brokerage) THEN
        RETURN 'office_not_acting';
    END IF;
    WITH appended AS (
        INSERT INTO listing.listing_version
            (listing_id, version, status, published_at, updated_at, primary_pnu, place_id, contract, attributes,
             owner_member_id, brokerage_id, business_id, written_as, action)
        VALUES (newest.listing_id, newest.version + 1, newest.status, newest.published_at, newest.updated_at,
            newest.primary_pnu, newest.place_id, newest.contract, newest.attributes, owner, brokerage, business,
            'system', 'import')
        RETURNING *
    )
    INSERT INTO listing.outbox_event (event_id, type, payload, occurred_at)
    SELECT gen_random_uuid(), 'listing.version.appended.v1', jsonb_build_object('listing_id', listing_id,
        'version', version, 'status', status, 'contract', contract, 'recorded_at', recorded_at,
        'owner_member_id', owner_member_id, 'listing', jsonb_build_object('listing_id', listing_id, 'status', status,
            'version', version, 'published_at', published_at, 'updated_at', updated_at, 'primary_pnu', primary_pnu,
            'place_id', place_id) || attributes), recorded_at
    FROM appended;
    RETURN 'linked';
END;
$$;
REVOKE ALL ON FUNCTION listing.old_listing_gets_its_owner(uuid, uuid, uuid, uuid) FROM PUBLIC;

-- The old Gongzzang members' document photos (owner 2026-12-21): the import (config/gongzzang-member-import.contract.json
-- documents) copies each file a member it made held in the old service into the member bucket beside their key, so the
-- erasure run deletes it with them (MemberKeys::shred), as it does an uploaded certificate.
--
-- A business registration is a business certificate of source gongzzang-import, not yet read (unread_reason
-- not_read): what the certificate says is read later, as an upload's is. Every other document is a broker document.

ALTER TABLE member.business_certificate
    ADD COLUMN source text NOT NULL DEFAULT 'upload' CHECK (source IN ('upload', 'gongzzang-import'));

CREATE TABLE member.broker_document (
    document_id uuid PRIMARY KEY,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    -- What the old service called it (broker_office_document.document_type), or license for a member's own license.
    document_type text NOT NULL CHECK (length(btrim(document_type)) > 0),
    -- Its name among its member's objects, beside their key (prefix<member_id>/<object_key>).
    object_key text NOT NULL CHECK (length(object_key) > 0),
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    media_type text NOT NULL CHECK (media_type IN ('image/jpeg', 'image/png', 'application/pdf')),
    bytes integer NOT NULL CHECK (bytes > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    -- A run again keeps no file twice.
    UNIQUE (member_id, sha256)
);

CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.business_certificate
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();
CREATE TRIGGER import_writes_only_its_members BEFORE INSERT ON member.broker_document
    FOR EACH ROW EXECUTE FUNCTION member.import_writes_only_its_members();

-- A member's photo of their business registration certificate (사업자등록증), read once by Amazon Textract as it is
-- uploaded (config/member.contract.json BusinessCertificate): the claim's fields are filled as the certificate writes
-- them, and its 업태·종목 kept, which the tax office's API never returns. Append-only, the member service's alone.
--
-- The photo is kept beside its member's data key in the member bucket (contract member_api.contact_keys), outside every
-- database backup; the erasure run deletes the row, and every object under the member with their key (member_activity).
-- The 대표's birth date or resident number on the certificate is never kept, nor its text.

CREATE TABLE member.business_certificate (
    certificate_id uuid PRIMARY KEY,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    -- Its name among its member's objects, beside their key (prefix<member_id>/<object_key>).
    object_key text NOT NULL CHECK (length(object_key) > 0),
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    media_type text NOT NULL CHECK (media_type IN ('image/jpeg', 'image/png', 'application/pdf')),
    bytes integer NOT NULL CHECK (bytes > 0),
    -- What was read: the number, or why none was (Textract read no text, or no 등록번호 in it).
    business_no text CHECK (business_no ~ '^[0-9]{10}$'),
    unread_reason text CHECK (length(btrim(unread_reason)) > 0),
    trade_name text CHECK (length(btrim(trade_name)) BETWEEN 1 AND 200),
    start_date date,
    address text CHECK (length(btrim(address)) BETWEEN 1 AND 300),
    -- 업태 and 종목, each as the certificate writes it.
    sectors text[] NOT NULL DEFAULT '{}',
    items text[] NOT NULL DEFAULT '{}',
    recorded_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT read_or_why_not CHECK ((unread_reason IS NULL) = (business_no IS NOT NULL))
);

CREATE INDEX business_certificate_member ON member.business_certificate (member_id);

-- Each upload that reaches Textract, whatever came of it, taken before the paid read under a lock on the member, so
-- x-member.certificates.per_day bounds the reads themselves, concurrent ones included.
CREATE TABLE member.business_certificate_attempt (
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    attempted_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX business_certificate_attempt_member ON member.business_certificate_attempt (member_id, attempted_at);

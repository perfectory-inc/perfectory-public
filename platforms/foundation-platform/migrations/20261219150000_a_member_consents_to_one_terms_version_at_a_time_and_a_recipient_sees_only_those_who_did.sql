-- Consent (root ADR-0664 §6): the terms versions the service publishes from config/member-consent-terms.contract.json,
-- each kept as published and never changed, and a ledger of each member's consent to or withdrawal from one version,
-- only ever added to. A recipient sees a customer's contact only while that customer's current row for the current
-- third-party version is a consent.
CREATE TABLE member.consent_terms (
    terms_id text PRIMARY KEY CHECK (terms_id ~ '^[a-z0-9][a-z0-9-]{0,62}$'),
    kind text NOT NULL CHECK (kind IN ('third_party', 'marketing')),
    effective_from date NOT NULL,
    body jsonb NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE member.consent (
    consent_id uuid PRIMARY KEY,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    terms_id text NOT NULL REFERENCES member.consent_terms (terms_id),
    given boolean NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX consent_member_terms ON member.consent (member_id, terms_id, recorded_at DESC);

CREATE VIEW member.consent_current AS
SELECT DISTINCT ON (member_id, terms_id) *
FROM member.consent
ORDER BY member_id, terms_id, recorded_at DESC, consent_id DESC;

CREATE VIEW member.consent_terms_current AS
SELECT DISTINCT ON (kind) *
FROM member.consent_terms
WHERE effective_from <= current_date
ORDER BY kind, effective_from DESC, recorded_at DESC;

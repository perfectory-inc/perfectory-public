-- When a member's account signed in or out (config/privacy-retention.contract.json access_record): only added to, and
-- each row ended by its age alone. The account is Zitadel's number, not the member, whom a first sign-in does not have yet.
CREATE TABLE member.access_record (
    access_id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('login', 'logout')),
    zitadel_sub text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now()
);
-- Rows come in the order of their time, and the daily ending reads them by it.
CREATE INDEX access_record_recorded_at ON member.access_record USING brin (recorded_at);

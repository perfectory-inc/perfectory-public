-- What a request sent again is told from (service-shell once.rs, `Idempotency-Key`): one row a request that was done, for
-- every service. `id` is a hash of who asked, where, and the key; `request` of what it said; `answer` what it was given,
-- sealed with another hash of the first, which the store never holds. No row says whose it is, so none goes with a
-- member; each is let go of after a day.
CREATE SCHEMA service;

CREATE TABLE service.answered (
    id bytea PRIMARY KEY,
    request bytea NOT NULL,
    -- None from the commit of the work until its answer is written, a moment later.
    answer bytea,
    asked_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX answered_asked_at ON service.answered (asked_at);

-- A request for a deal no longer keeps its key: the row above does.
ALTER TABLE member.deal_request ALTER COLUMN idempotency_key DROP NOT NULL;

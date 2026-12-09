-- Root ADR-0639 (W125 NV-13): a delivery that keeps failing stops after five attempts and is set
-- aside, so it neither retries forever nor holds the head of the oldest-first claim.
-- attempts counts claims (a worker that died mid-delivery counted too); last_error is the last
-- recorded failure; quarantined_at marks a row out of delivery until an operator clears it.

ALTER TABLE outbox_event
    ADD COLUMN IF NOT EXISTS attempts integer NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS last_error text,
    ADD COLUMN IF NOT EXISTS quarantined_at timestamptz;

DROP INDEX IF EXISTS outbox_claimable_idx;
CREATE INDEX outbox_claimable_idx
    ON outbox_event(created_at)
    WHERE published_at IS NULL AND quarantined_at IS NULL;

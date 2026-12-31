-- The wrong passwords of the last minute and the last day (config/privacy-retention.contract.json access_record), one
-- count for every copy of the service: by a browser that signed in before, or by the name typed for all the others
-- together. `counted` is a keyed hash of either. A row says nothing once its day is over, and the daily erasure run
-- deletes it. Unlogged: a count that a crash empties does no harm, and it reaches no backup.
-- member.wrong_password, which the release before this one counts in, goes with the next.
SET LOCAL lock_timeout = '10s';

CREATE UNLOGGED TABLE member.password_try (
    counted bytea PRIMARY KEY,
    minute_from timestamptz NOT NULL DEFAULT now(),
    in_minute integer NOT NULL DEFAULT 1,
    day_from timestamptz NOT NULL DEFAULT now(),
    in_day integer NOT NULL DEFAULT 1
);
-- When the member last set a password with us: a browser is known since then alone, so a new password ends every
-- browser known before it.
ALTER TABLE member.member ADD COLUMN password_set_at timestamptz;

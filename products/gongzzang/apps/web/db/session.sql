-- The web's own tables: sessions, the lock a refresh holds, and the windows its limits count in. Each row has an end and
-- reads as absent after it; the web deletes the ended ones (lib/session/sweep.ts). Applied whole before each deployment
-- of the web, so it only adds what is missing.
CREATE TABLE IF NOT EXISTS web_session (
    sid text PRIMARY KEY,
    data jsonb NOT NULL,
    expires_at timestamptz NOT NULL
);
CREATE INDEX IF NOT EXISTS web_session_expires_at ON web_session (expires_at);

CREATE TABLE IF NOT EXISTS single_flight_lock (
    key text PRIMARY KEY,
    token text NOT NULL,
    expires_at timestamptz NOT NULL
);
CREATE INDEX IF NOT EXISTS single_flight_lock_expires_at ON single_flight_lock (expires_at);

-- How many requests came in one fixed window: this window's and the last one's stand for a sliding one, so a row lives
-- for two.
CREATE TABLE IF NOT EXISTS rate_limit_window (
    key text NOT NULL,
    window_start timestamptz NOT NULL,
    hits integer NOT NULL,
    expires_at timestamptz NOT NULL,
    PRIMARY KEY (key, window_start)
);
CREATE INDEX IF NOT EXISTS rate_limit_window_expires_at ON rate_limit_window (expires_at);

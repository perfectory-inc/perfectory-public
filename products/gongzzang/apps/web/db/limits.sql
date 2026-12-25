-- How many requests came in one fixed window: this window's and the last one's stand for a sliding one, so a row lives
-- for two and reads as absent after it. The web deletes the ended ones (lib/session/sweep.ts). Applied whole before each
-- deployment of the web, after the sessions' tables (packages/web-session/session.sql), so it only adds what is missing.
CREATE TABLE IF NOT EXISTS rate_limit_window (
    key text NOT NULL,
    window_start timestamptz NOT NULL,
    hits integer NOT NULL,
    expires_at timestamptz NOT NULL,
    PRIMARY KEY (key, window_start)
);
CREATE INDEX IF NOT EXISTS rate_limit_window_expires_at ON rate_limit_window (expires_at);

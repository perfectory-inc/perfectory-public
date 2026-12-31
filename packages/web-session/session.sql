-- What packages/web-session keeps, in each web's own database. Each row has an end and reads as absent after it; the web
-- deletes the ended ones. Applied whole before each deployment, so it only adds what is missing.

-- One browser signed in. `id` is the SHA-256 of its cookie, so no cookie can be made from this table. `held` carries live
-- refresh tokens: the table and every backup of it are secrets.
CREATE TABLE IF NOT EXISTS open_session (
    id text PRIMARY KEY,
    person text NOT NULL,
    signed_in_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    -- Until then one request alone renews its tokens: a refresh token works once.
    renewing_until timestamptz NOT NULL DEFAULT '-infinity',
    held jsonb NOT NULL
);
-- The browser as it named itself at the sign-in, and when it last asked for something: told to the person, who may end it.
ALTER TABLE open_session ADD COLUMN IF NOT EXISTS browser text;
ALTER TABLE open_session ADD COLUMN IF NOT EXISTS used_at timestamptz NOT NULL DEFAULT now();
CREATE INDEX IF NOT EXISTS open_session_person ON open_session (person);
CREATE INDEX IF NOT EXISTS open_session_expires_at ON open_session (expires_at);

-- One sign-in on its way to the issuer and back, by the SHA-256 of its `state`. `browser` is the hash of the cookie the
-- browser that began it was given.
CREATE TABLE IF NOT EXISTS pending_sign_in (
    id text PRIMARY KEY,
    browser text NOT NULL,
    expires_at timestamptz NOT NULL,
    held jsonb NOT NULL
);
CREATE INDEX IF NOT EXISTS pending_sign_in_browser ON pending_sign_in (browser);
CREATE INDEX IF NOT EXISTS pending_sign_in_expires_at ON pending_sign_in (expires_at);

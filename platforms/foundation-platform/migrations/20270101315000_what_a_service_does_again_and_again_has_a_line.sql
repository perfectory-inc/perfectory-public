-- What a service does again and again beside its requests (service-shell rounds.rs): one row a round, for every service.
-- The row says when the round is next due, so of a service's copies one does it, and when it was last done, so a round
-- that fails in a service that starts again and again is found late all the same. A service's login sees and writes its own
-- rows alone: none can put off another's.
CREATE TABLE service.round (
    done_by text NOT NULL DEFAULT current_user,
    name text NOT NULL,
    due_at timestamptz NOT NULL,
    -- From when its first time was due until it is done once.
    done_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (done_by, name)
);
ALTER TABLE service.round ENABLE ROW LEVEL SECURITY;
CREATE POLICY its_own ON service.round USING (done_by = current_user);

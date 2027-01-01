-- The audit record is kept by its one locked copy outside the database (contract audit.copy). Where the public log held each
-- digest is read and written by nothing since, and no role may read it since the release before this one.
SET LOCAL lock_timeout = '10s';

-- squawk-ignore ban-drop-function -- the digest job stopped calling it two releases ago
DROP FUNCTION audit.witness_digest(bigint, jsonb);
-- squawk-ignore ban-drop-table -- as above
DROP TABLE audit.digest_witness;

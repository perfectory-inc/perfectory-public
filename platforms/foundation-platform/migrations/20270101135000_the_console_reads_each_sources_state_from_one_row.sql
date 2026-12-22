-- The console's data status: what Dagster's incident sensor judged of every source, and when it last judged
-- (orchestration/foundation_dagster/data_status.py). One row, written over: it says how things are now, and Dagster holds
-- the history. foundation-api reads it; the sensor's role writes it (infra/aws/foundation-runtime-grants-aws.sql).
CREATE TABLE catalog.data_status (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    judged_at timestamptz NOT NULL,
    document jsonb NOT NULL
);

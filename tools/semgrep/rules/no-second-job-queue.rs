// Fixture for tools/semgrep/rules/no-second-job-queue.yml (`opengrep scan --test`). Not compiled.

// The JobBus claim before W123i: a lease/claim queue beside Dagster's partitions and retries.
const CLAIM_SQL: &str = r#"
    WITH next_job AS (
        SELECT job_id FROM catalog.collection_job
        WHERE state = 'queued' AND available_at <= now()
        ORDER BY available_at
        LIMIT 1
        // ruleid: no-second-job-queue
        FOR UPDATE SKIP LOCKED
    )
    UPDATE catalog.collection_job SET state = 'leased' FROM next_job
"#;

// The same claim, written on one line in lower case.
// ruleid: no-second-job-queue
const ONE_LINE: &str = "select id from work where due for update skip locked limit 10";

// A plain row lock is not a queue.
// ok: no-second-job-queue
const LOCK_ONE: &str = "SELECT id FROM catalog.parcel WHERE pnu = $1 FOR UPDATE";

// NOWAIT fails instead of skipping: still one row, not a queue.
// ok: no-second-job-queue
const LOCK_OR_FAIL: &str = "SELECT id FROM catalog.parcel WHERE pnu = $1 FOR UPDATE NOWAIT";

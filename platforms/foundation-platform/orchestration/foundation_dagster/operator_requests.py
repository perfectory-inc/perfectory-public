"""The console's run-now requests on AWS, in this code location.

foundation-api records an operator's run_now in the append-only ledger catalog.operator_action, under a staff identity
with a reason and a ten-minute expiry; on AWS that row is the request (it writes no file: there is no switch directory).
The sensor operator_run_now reads the rows recorded since its cursor, as the role foundation_operator_requests, which may
SELECT that table and nothing else (infra/aws-base foundation-runtime-grants-aws.sql), and asks for one run of each request's
lane job:

- run_key is the request's id, so Dagster starts a request once however often a tick reads it;
- the run is the job's, with the job's own run tags (its lane's role, size and lane tag); the request adds only
  foundation/operator_request (the ledger row) and foundation/operator (the staff member), never a tag of the caller's;
- a request past its expiry, or for a job this location does not define (`<job>_job`), starts nothing and is logged;
- only the staff task's role foundation_staff may insert a row (foundation-runtime-grants-aws.sql): every lane run
  connects as the runtime role, so no run can ask for another lane's job; a row stamped in the future waits for its time.

The staff task reaches no part of Dagster (2026-12-11 review: a GraphQL path from the task that holds the console's
tunnel would have let it launch any job with any run tags). A stop, a pause and the rest are refused by foundation-api
before the ledger on AWS.
"""

import datetime
import json
import os

from dagster import RunRequest, SensorEvaluationContext, SkipReason, sensor

from foundation_dagster import instigators

SENSOR = "operator_run_now"
REQUEST_TAG = "foundation/operator_request"
ACTOR_TAG = "foundation/operator"
# The rows read in one tick: a page, not a bound; the cursor moves past what was read.
PAGE = 100
QUERY = ("SELECT id::text, job_id, actor, requested_at, expires_at FROM catalog.operator_action "
         "WHERE action = 'run_now' AND (requested_at, id::text) > (%s, %s) AND requested_at <= now() "
         "ORDER BY requested_at, id::text LIMIT %s")
# The first tick starts at the newest request: an older one has expired (ten minutes) or was the host's.
NEWEST = "SELECT requested_at, id::text FROM catalog.operator_action ORDER BY requested_at DESC, id::text DESC LIMIT 1"
EPOCH = "1970-01-01T00:00:00+00:00"


def job_name(job_id):
    """The lane job a console job id names (definitions.lane_job_name)."""
    return f"{job_id}_job"


def connect():
    import psycopg2

    return psycopg2.connect(host=os.environ["FOUNDATION_PLATFORM_OPERATOR_REQUESTS_HOST"],
                            port=int(os.environ["FOUNDATION_PLATFORM_OPERATOR_REQUESTS_PORT"]),
                            dbname=os.environ["FOUNDATION_PLATFORM_OPERATOR_REQUESTS_DB"],
                            user=os.environ["FOUNDATION_PLATFORM_OPERATOR_REQUESTS_USER"],
                            password=os.environ["FOUNDATION_PLATFORM_OPERATOR_REQUESTS_PASSWORD"],
                            sslmode="verify-full", connect_timeout=10, application_name=SENSOR)


def decide(rows, jobs, now, whole):
    """What each request read asks: (run requests, skipped lines). rows: (id, job_id, actor, requested_at, expires_at);
    jobs: {name: job}. A job of a table cut into 시도 (sido_partitions) runs every 시도: in one run when `whole` names its
    lane ({lane: that run's tags}, collect_lane.in_one_run), else one run a partition."""
    runs, skipped = [], []
    for request, job_id, actor, _, expires_at in rows:
        job = job_name(job_id)
        if job not in jobs:
            skipped.append(f"{request}: no job {job} on AWS")
        elif expires_at is None or expires_at <= now:
            skipped.append(f"{request}: {job} expired at {expires_at}")
        else:
            parts = jobs[job].partitions_def if job_id not in whole else None
            runs.extend(RunRequest(run_key=request if partition is None else f"{request}:{partition}", job_name=job,
                                   partition_key=partition,
                                   tags={REQUEST_TAG: request, ACTOR_TAG: actor, **whole.get(job_id, {})})
                        for partition in (parts.get_partition_keys() if parts is not None else [None]))
    return runs, skipped


def run_now_sensor(jobs, platform, whole=None, read=None, now=None):
    """The sensor over the lane jobs `jobs` ({name: job}); `whole` as `decide` takes it, `read` and `now` are the tests'."""

    def ledger(cursor):
        with connect() as connection, connection.cursor() as rows:
            if cursor is None:
                rows.execute(NEWEST)
                return None, rows.fetchone()
            rows.execute(QUERY, (cursor[0], cursor[1], PAGE))
            return rows.fetchall(), None

    read = read or ledger
    clock = now or (lambda: datetime.datetime.now(datetime.UTC))

    @sensor(name=SENSOR, jobs=list(jobs.values()), default_status=instigators.default_status(platform),
            minimum_interval_seconds=30)
    def operator_run_now(context: SensorEvaluationContext):
        if not context.cursor:
            _, newest = read(None)
            start = [newest[0].isoformat(), newest[1]] if newest else [EPOCH, ""]
            context.update_cursor(json.dumps(start))
            return SkipReason("started at the newest request in the ledger")
        cursor = json.loads(context.cursor)
        rows, _ = read((datetime.datetime.fromisoformat(cursor[0]), cursor[1]))
        if not rows:
            return SkipReason("no new run-now request")
        runs, skipped = decide(rows, jobs, clock(), whole or {})
        for line in skipped:
            context.log.warning(f"run-now not started: {line}")
        last = rows[-1]
        context.update_cursor(json.dumps([last[3].isoformat(), last[0]]))
        return runs or SkipReason(f"{len(skipped)} request(s) started nothing")

    return operator_run_now


def sensors(jobs, platform, whole):
    """The sensor over the lane jobs of this location (`<job>_job`, by name), none when there is no lane job; `whole` as
    `decide` takes it."""
    lane_jobs = {job.name: job for job in jobs if job.name.endswith("_job") and not job.name.endswith("_files_job")}
    return [run_now_sensor(lane_jobs, platform, whole)] if lane_jobs else []

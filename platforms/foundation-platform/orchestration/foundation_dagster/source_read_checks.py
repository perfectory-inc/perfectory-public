"""A source whose provider drops what has ended is held to its reads by Dagster's own freshness check
(root ADR-0614).

The endpoint catalog says which providers keep no history (`provider_retention.keeps_history: false`),
and each collect job that reads such a source declares `expected_outcome.landed_within_hours` in its
definition (orchestration/tests/test_job_outcomes.py derives the jobs from the catalog and refuses a
missing declaration). Here that bound is a freshness check, nothing home-made:

- one external asset per such job, `source_read/<job id>`: "this collector read its source to the end";
- the op that runs the job logs a materialization of it when the run ended `changed` or `unchanged`
  (foundation_dagster/lanes.py): a board with nothing new was still read, a run that failed, waited or was skipped was not;
- foundation_dagster/lanes.py gives each asset a `FreshnessPolicy` at the bound, which the daemon evaluates.

The check is there whether or not the job is enabled and reads Dagster's event log, which switching a
job off and on does not reset: 2026-10-21..11-05 the court auction collector was switched off for 16
nights and, being off, was judged by nothing, and the site had dropped those nights' ended listings
by the time it ran again. Nothing here names a host, a unit or a file: the check moves with Dagster.
"""


GROUP = "source_reads"
KEY_PREFIX = "source_read"
# The outcomes of a run that read its source to the end (job_outcomes.DONE).
READ = ("changed", "unchanged")


def bounds(jobs):
    """job id -> the hours within which it must have read its source, for every job (an `aws_jobs` entry)
    that declares them."""
    return {job["id"]: hours for job in jobs
            if (hours := (job.get("expected_outcome") or {}).get("landed_within_hours"))}


def read_key(job_id):
    from dagster import AssetKey

    return AssetKey([KEY_PREFIX, job_id])


def assets(jobs):
    """One external asset per collector held to its reads."""
    from dagster import AssetSpec

    return [AssetSpec(read_key(job_id), group_name=GROUP, kinds={"source"},
                      description=f"{job_id} read its source to the end (root ADR-0614)",
                      metadata={"job": job_id, "landed_within_hours": hours})
            for job_id, hours in sorted(bounds(jobs).items())]


def read(job_id, outcome):
    """The materialization a run of `job_id` that ended `outcome` logs, or None when it did not read
    its source to the end."""
    from dagster import AssetMaterialization

    if outcome not in READ:
        return None
    return AssetMaterialization(read_key(job_id), metadata={"outcome": outcome, "job": job_id})


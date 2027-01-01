"""A person's word on which edition of a lane's tables readers read: `table_release_job` (prod-check launch-run's `job`
release).

The tables a lane writes are read at one mark (config/table-releases.v1.json), so one run takes every reader of them back
to the edition before the one they read and holds them there, whatever the lane writes meanwhile (`to` before), or lets
them go on to where the tables stand (`to` newest). It moves the mark alone, no row (the publisher's lakehouse-release),
and tells Dagster what is read now as the lane's own contract step does (lanes.tell_readers): the lanes that read the
tables start.

It is one job for every lane, for nobody but a person asks for it, and its run is launched with the lane's own task role,
which alone may change the lane's tables."""

import json

from foundation_dagster import collect_lane

TABLE_RELEASES = collect_lane.PLATFORM_ROOT / "config" / "table-releases.v1.json"
RELEASE_PROPERTY = "foundation.release"
CURRENT = "__current"
NAME = "table_release"
JOB, OP = f"{NAME}_job", f"{NAME}_move"
# launch-run's `job`, and what it is given.
RELEASE = "release"
ARGUMENTS = {"lane", "job", "to", "reason"}
# `to`: the publisher's words (lakehouse_release.rs).
EDITIONS = ("before", "newest")


def carriers(tables):
    """{table: the one that carries the mark it is read at} (lakehouse_domain released_with): the first of the tables one
    lane writes, itself when its lane writes no other. A current table is read at its history's."""
    releases = json.loads(TABLE_RELEASES.read_text(encoding="utf-8"))["releases"]
    first_of = {table: first for first, others in releases.items() for table in (first, *others)}
    return {table: first_of.get(history, history) for table in tables for history in [table.removesuffix(CURRENT)]}


def mark(metadata):
    """The mark in the catalog metadata of a table that carries one (lakehouse_infrastructure Release); None without."""
    text = (metadata.get("properties") or {}).get(RELEASE_PROPERTY)
    return json.loads(text) if text else None


def read_at(table, marked):
    """What the mark `marked` says of `table` alone: the run and the snapshot of the edition readers read, and of the one
    before it; None where there is no such edition."""
    if not marked:
        return None
    named = marked["tables"].get(table.removesuffix(CURRENT), {}).get("current" if table.endswith(CURRENT) else "log")
    return {"run": marked["run"], "snapshot": named, "before": read_at(table, marked.get("before")),
            **{word: True for word in ("held", "part") if marked.get(word)}}


def table_of(lane):
    """A table lane `lane` writes, which stands for all of them; ValueError when it writes none."""
    written = collect_lane.lakekeeper_declaration()["lanes"].get(lane, {}).get("write")
    if lane not in collect_lane.contract()["collect"]["lanes"] or not written:
        raise ValueError(f"lane is one that writes tables; {lane} does not")
    return written[0]


def run_config(args):
    """launch-run's run config of a run of this job; ValueError when `args` are not a release's."""
    if set(args) != ARGUMENTS or not all(isinstance(each, str) for each in args.values()) or args["to"] not in EDITIONS:
        raise ValueError(f"job {RELEASE} takes {sorted(ARGUMENTS)}, and `to` is one of {EDITIONS}")
    table_of(args["lane"])
    return {"ops": {OP: {"config": {"lane": args["lane"], "to": args["to"]}}}}


def release_job(platform, tell_readers):
    """The job; `tell_readers` is lanes.tell_readers."""
    from dagster import job, op

    @op(name=OP, config_schema={"lane": str, "to": str})
    def move(context):
        import boto3

        lane = context.op_config["lane"]
        try:
            moved = collect_lane.branch_command(
                ["lakehouse-release", context.op_config["to"], table_of(lane), "--run", context.run.run_id], lane,
                boto3.client("ssm", region_name=platform["region"]), {})
        except (ValueError, collect_lane.NotReady, collect_lane.RunFailed) as error:
            # A person asked once: it is asked again by a person.
            raise collect_lane.deterministic_failure(context, f"{lane} release: {error}") from None
        tell_readers(context, lane, moved)

    @job(name=JOB, description="Takes the readers of a lane's tables back to the edition before the one they read and "
                               "holds them there, or lets them go on, by hand; it moves no row.")
    def released():
        move()

    return released

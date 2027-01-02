"""A lane's own code change (owner 10-31: all data follows code changes; coordinator 2026-12-18: one rule for every
lane started by its inputs, no list of exceptions).

A lane's code version is the digest of the texts its run derives rows with (collect_lane.code_version), and Dagster
records it on each materialization (`dagster/code_version`). While what a lane last settled (alerts.settled) is of
another version, its run is held without the owner's approval (held), and an approved run gives the command the new
version (REBUILD_ENV, the publisher's foundation_publisher_core::code_change). A command that read it rebuilds what the
version owes and commits; one that reports "unchanged" under it rebuilt nothing, so its outcome is NOT_REBUILT
(outcome): that materialization settles nothing (alerts.settled passes over it), the lane stays held, and it stays on
the owner's January list (prod_check code-changed-lanes).

Dagster-free: the default CI runner's tests (test_aws_*) import it."""

from foundation_dagster import code_versions, collect_lane

REBUILD_ENV = collect_lane.env_name("REBUILD_CODE_VERSION")
NOT_REBUILT = "not_rebuilt"
# The outcomes of a run that built nothing, though Dagster takes its tables as materialized (alerts.settled).
BUILT_NOTHING = (NOT_REBUILT, collect_lane.WAITING, collect_lane.HELD)
# The summary field a command names the version in when it read it and the version owed nothing to write.
REBUILT_UNDER = "rebuilt_under"
# The summary field a commit names the edition in that it stopped before, for want of its export (silver_refresh.rs).
WAITS_FOR_EXPORT = "waits_for_export"
# What a command reports when it wrote nothing: under a rebuild, the version was not read.
UNWRITTEN = ("unchanged", "skipped")


def rebuilds(lane):
    """Whether a new code version of `lane` owes a rebuild: a load's does. A collector's code starts nothing
    (definitions.start_condition), a backup (`management`: the customers' photos' copy) copies what its copy lacks
    whatever the code, so held for an approval it left the next photo without a copy (2026-12-26), and a lane that says
    it `rebuilds` nothing puts in service what other lanes built, each under its own version."""
    return collect_lane.started_by_inputs(lane) and not lane.get("management") and lane.get("rebuilds", True)


def changed(versions):
    """The code version the run's assets moved to, None for none: `versions` are (the code version, the code version of
    what it last settled or None) of each asset the run selected. One never settled moved nowhere (its first run reads
    everything anyway)."""
    moved = sorted({now for now, before in versions if now is not None and before is not None and before != now})
    return moved[0] if moved else None


def awaited(versions):
    """The code version the run's assets wait for an approval of, None for none: the one they `changed` to, or the one an
    asset never settled is first built under. A first build reads as much as a rebuild and nobody priced it (coordinator
    2026-12-28); it is told no version to rebuild under (environment), for there is nothing of another to replace."""
    return changed(versions) or next(iter(sorted({now for now, before in versions if now is not None and before is None})), None)


def together(lane, versions):
    """`versions` of a document's sections (collect_lane.sections), or of the tables of a run of several, as of one thing: what the owner approves, and the
    command is told, is the lane's version of them all, however many moved. One that settled under its own stands at it."""
    if "sections" not in lane and not code_versions.by_table(lane):
        return versions
    whole = collect_lane.code_version(lane)
    return [(whole, whole if before == now else before) for now, before in versions]


def approval(platform, job_id, tags, versions):
    """The owner's approval of a run's rebuild, its reason or "": the run's APPROVED_TAG (a run a person starts), or the
    contract's approval of the very code version the lane moved to (checks.code_changed.approved: the owner's national
    run started by the lanes' own conditions, owner 2026-12-19). A later code change is approved by nobody."""
    tagged = (tags.get(collect_lane.APPROVED_TAG) or "").strip()
    if tagged:
        return tagged
    entry = platform["checks"]["code_changed"].get("approved", {}).get(job_id)
    return entry["approved"] if entry and entry["version"] == awaited(versions) else ""


def refuse_past_cost(context):
    """Ends a run that Dagster's run retries started again after the run before it was stopped at its approved cost
    (`dagster/max_runtime`, collect_lane.run_tags; owner 2026-12-19: over the approved cost, stop and report). Dagster
    reports that stop without a failure reason, so no tag keeps its run retries off it as off a failed step's (1.13.27
    run_monitoring.check_run_timeout, retries.auto_reexecution_should_retry_run)."""
    ceiling = context.run.tags.get("dagster/max_runtime")
    if ceiling is None or "dagster/retry_number" not in context.run.tags:
        return
    before = context.instance.get_run_record_by_id(context.run.parent_run_id)
    if before and before.start_time and before.end_time and before.end_time - before.start_time >= float(ceiling):
        raise collect_lane.deterministic_failure(
            context, f"the run before this one was stopped at its approved cost ({ceiling} s); not run again")


def held(lane, approved, versions):
    """The code version a lane's run is held at, None to run it: one that `rebuilds` whose assets moved to another code
    version, or were never built, runs only when `approved` (definitions.APPROVED_TAG): it would build under the new
    code, a national run (owner 2026-12-17)."""
    return None if not rebuilds(lane) or approved else awaited(versions)


def refuse_in_plan(context, job_id, text, report=None):
    """Ends a run of the approved plan that built nothing, being held or waiting for an input, or that stopped before some
    of its tables (`report`: what it finished, which Dagster's run retries go on from), as a failure: the plan takes a
    run's success for its lane rebuilt (approved_rebuilds.owed) and asks for the next, which would read rows the old code
    built."""
    if collect_lane.PLAN_TAG in context.run.tags:
        raise collect_lane.deterministic_failure(context, f"{job_id}: in the approved plan, and not built whole: {text}",
                                                 report=report)


def environment(lane, versions):
    """The code version a lane rebuilds under (REBUILD_ENV), nothing when its assets did not move or it never `rebuilds`."""
    version = changed(versions) if rebuilds(lane) else None
    return {REBUILD_ENV: version} if version else {}


def refuse_unrebuilt(context, job_id, lane, approved, versions, why, report=None):
    """Ends an approved run that did not rebuild all it was asked to as a failure: the plan's next lane, and whoever
    launched it, would take its success for rows the new code built (`why`: what the command said instead; `report` as
    refuse_in_plan). A run of a day's inputs waits in peace, for its lane rebuilds nothing (environment)."""
    asked = environment(lane, versions).get(REBUILD_ENV)
    if approved and asked:
        raise collect_lane.deterministic_failure(
            context, f"{job_id}: approved to rebuild under code version {asked} and did not: {why}", report=report)


def outcome(word, extra, summary=None):
    """A run's outcome as Dagster records it: NOT_REBUILT for a command that wrote nothing although `extra` (the run's
    environment) asked it to rebuild and its `summary` does not name that version (REBUILT_UNDER: it read it, and the
    version owed nothing to write), or that left an edition waiting for its export (WAITS_FOR_EXPORT: edition_lane.py),
    else what the command reported. A build told the version its tables were built
    under (collect_lane.CODE_VERSION_ENV, after a probe that changed nothing: definitions.EFFECTIVE) rebuilds nothing."""
    rebuild = extra.get(REBUILD_ENV) if collect_lane.CODE_VERSION_ENV not in extra else None
    summary = summary or {}
    unread = word in UNWRITTEN and summary.get(REBUILT_UNDER) != rebuild
    return NOT_REBUILT if rebuild and (unread or summary.get(WAITS_FOR_EXPORT)) else word

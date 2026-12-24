"""The default state of each instigator that starts a run: a schedule, or a sensor with a target (a job or an asset
selection). Its definition says which of two it is by the function it calls:

- `default_status`, what collects or builds data (a lane, and what follows one: the outbox, a table's maintenance, the
  tile manifest, a person's run-now of a lane): RUNNING, or STOPPED while the contract pauses them
  (dagster.automation.paused), so a sensor new in a release starts no run; lowering the flag restarts them all, each
  whose state is its code's (prod-check instigators reset). While the owner's approved rebuilds run
  (checks.code_changed.approved, empty outside them), their sensor alone starts these runs (approved_rebuilds.py): a
  lane's own sensor would run a load again on each input the plan rebuilt.
- `job_status`, what keeps the platform itself (its audit chain, its event log, its members' erasure and standing): that
  pause has no end date, and none of these waits for a national run. One is held by its own `paused` alone.
- `lane_status`, a lane of the contract: data, unless its entry says `management` (the backup of the customers' photos)
  or `source_forgets`: a collector whose source deletes what it showed (after about `after_days`), so what a pause
  leaves unread is lost for good. It collects through the pause; what reads its Bronze waits with the rest.

An alarm, an observer or a sweep starts no run and stays RUNNING."""

from dagster import DefaultSensorStatus


def default_status(platform, status=DefaultSensorStatus):
    """What collects or builds data. `status` is DefaultSensorStatus or DefaultScheduleStatus."""
    rebuilding = bool(platform["checks"]["code_changed"].get("approved"))
    return status.STOPPED if platform["dagster"]["automation"]["paused"] or rebuilding else status.RUNNING


def job_status(job):
    """What keeps the platform itself: `job` is its own block of the contract."""
    return DefaultSensorStatus.STOPPED if job.get("paused") else DefaultSensorStatus.RUNNING


def lane_status(platform, lane):
    """A lane of the contract's collect.lanes."""
    return job_status(lane) if lane.get("management") or lane.get("source_forgets") else default_status(platform)


def rebuilds_status(platform):
    """The approved rebuilds' sensor: RUNNING unless the contract pauses what starts runs."""
    return DefaultSensorStatus.STOPPED if platform["dagster"]["automation"]["paused"] else DefaultSensorStatus.RUNNING

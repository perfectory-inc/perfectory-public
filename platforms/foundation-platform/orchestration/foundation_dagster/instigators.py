"""The default state of each instigator that starts a run: a schedule, or a sensor with a target (a job or an asset
selection). Its definition says which of two it is by the function it calls:

- `default_status`, what collects or builds data (a lane, and what follows one: the sources' delivery read, a table's maintenance, the
  tile manifest, a person's run-now of a lane): RUNNING, or STOPPED while the contract pauses them
  (dagster.automation.paused), so a sensor new in a release starts no run; lowering the flag restarts them all, each
  whose state is its code's (prod-check instigators reset). While approved rebuilds run (checks.code_changed.approved,
  empty outside them), their sensor alone starts these runs (approved_rebuilds.py): the lanes' own would run a load again on
  each input the plan rebuilt.
- RUNNING, what keeps the platform itself (starts.py `platform_automation`: the audit chain, the event log, the members'
  erasure and standing, and a lane its entry says is `management`): that pause has no end date, and none of these waits for
  a national run. One is held by its own `paused` alone (starts.unless_paused).

An alarm, an observer or a sweep starts no run and stays RUNNING."""

from dagster import DefaultSensorStatus, FreshnessPolicy

from foundation_dagster import collect_lane
from foundation_dagster.dagster_internals import get_smallest_cron_interval


def default_status(platform, status=DefaultSensorStatus):
    """What collects or builds data. `status` is DefaultSensorStatus or DefaultScheduleStatus."""
    rebuilding = bool(platform["checks"]["code_changed"].get("approved"))
    return status.STOPPED if platform["dagster"]["automation"]["paused"] or rebuilding else status.RUNNING


def lane_status(platform, lane):
    """The state of the sensor that asks for a lane of the contract's collect.lanes."""
    return DefaultSensorStatus.RUNNING if lane.get("management") else default_status(platform)


def rebuilds_status(platform):
    """The approved rebuilds' sensor: RUNNING unless the contract pauses what starts runs."""
    return DefaultSensorStatus.STOPPED if platform["dagster"]["automation"]["paused"] else DefaultSensorStatus.RUNNING


def each_beat(declared):
    """The freshness of what runs at a beat: the run of each beat has materialized by the next one, or the asset turns
    FAIL and alerts.py tells it, whatever kept the run away. A run that never starts fails nothing."""
    cron, timezone = collect_lane.cron_of(declared)
    return FreshnessPolicy.cron(deadline_cron=cron, lower_bound_delta=get_smallest_cron_interval(cron), timezone=timezone)

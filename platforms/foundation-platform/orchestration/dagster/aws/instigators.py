"""The default state of each instigator that starts a run: a schedule, or a sensor with a target (a job or an asset
selection). Each starts RUNNING, or STOPPED while the contract pauses them (dagster.automation.paused: December's
pause, owner 2026-12-19), so a sensor new in a release starts no run; lowering the flag restarts them all, each whose
state is its code's (prod-check instigators reset). While the owner's approved rebuilds run (checks.code_changed.approved,
empty outside them), their sensor alone starts runs (approved_rebuilds.py): a lane's own sensor would run a load again
on each input the plan rebuilt. An alarm, an observer or a sweep starts no run and stays RUNNING."""

from dagster import DefaultSensorStatus


def default_status(platform, status=DefaultSensorStatus):
    """`status` is DefaultSensorStatus or DefaultScheduleStatus."""
    rebuilding = bool(platform["checks"]["code_changed"].get("approved"))
    return status.STOPPED if platform["dagster"]["automation"]["paused"] or rebuilding else status.RUNNING


def rebuilds_status(platform):
    """The approved rebuilds' sensor: RUNNING unless the contract pauses what starts runs."""
    return DefaultSensorStatus.STOPPED if platform["dagster"]["automation"]["paused"] else DefaultSensorStatus.RUNNING

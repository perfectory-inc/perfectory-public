"""The default state of each instigator that starts a run: a schedule, or a sensor with a target (a job or an asset
selection). Each starts RUNNING, or STOPPED while the contract pauses them (dagster.automation.paused: December's
pause, owner 2026-12-19), so a sensor new in a release starts no run; lowering the flag restarts them all, each whose
state is its code's (prod-check instigators reset). An alarm, an observer or a sweep starts no run and stays RUNNING."""

from dagster import DefaultSensorStatus


def default_status(platform, status=DefaultSensorStatus):
    """`status` is DefaultSensorStatus or DefaultScheduleStatus."""
    return status.STOPPED if platform["dagster"]["automation"]["paused"] else status.RUNNING

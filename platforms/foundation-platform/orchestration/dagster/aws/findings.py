"""Whether a serving run left the service behind its Gold, judged by one check every by-PNU bake lane carries
(coordinator 2026-12-10, W134).

served_current: WARN when a serving run (a by-PNU bake) ended with the served packs reflecting another snapshot than the
Gold head it read, none included: a lane not cut over, or one whose publish left the service behind its Gold (the AWS
court-auction bake built its documents and failed at publish, and service kept the host's last pack: the Gold was fresh
and the served generation was not). The bake reports both in its outcome's summary (`findings`,
foundation_publisher_core::pipes::Findings, through Dagster Pipes), read from the lane's serving state it already reads.

Only the bake's command reports it (COMMAND), so only its lanes declare it: a check no run of a lane could judge would
stand there without a result (root ADR-0647, addendum 2026-12-11). A bake run that reports no Gold head (a waiting run)
judges nothing: the check is not judged (definitions.in_selection), as the step gives every check it was asked for. A failure is the lane's incident
(alerts.alarm_on_lane_incidents: one message per lane, one line when the check passes again), not the check alarm's.

The same incident sensor holds the silences a run cannot report, as a lane that never ran: a collector its beat's run
did not materialize (every collector's freshness, definitions.freshness_policy), a load behind its inputs for a day
(alerts.judge_behind) and a sensor whose stored state a hand set against its code (alerts.judge_drift).
"""

from dagster import AssetCheckResult, AssetCheckSeverity, AssetCheckSpec

SERVED_CURRENT = "served_current"
CHECKS = (SERVED_CURRENT,)
# The summary's entry a command reports them in.
SUMMARY_KEY = "findings"
# The command that reports them: the by-PNU bake's (by_pnu_bake_lane.rs, foundation_publisher_core::pipes::Findings).
COMMAND = "run-by-pnu-bake"


def specs(key, command):
    """The check of a lane's own asset `key` when the lane's `command` reports it: not blocking, as the packs it speaks
    of are already served."""
    return [AssetCheckSpec(SERVED_CURRENT, asset=key, description=(
        "At the end of a serving run the served packs reflect the Gold head it read (findings.py)."))] * (command == COMMAND)


def results(key, summary):
    """The check of `key` from the run's reported `summary`: none of a run that reports no Gold head it read."""
    found = (summary or {}).get(SUMMARY_KEY) if isinstance(summary, dict) else None
    gold = found.get("gold_snapshot") if isinstance(found, dict) else None
    if gold is None:
        return []
    served = found.get("served_snapshot")
    return [AssetCheckResult(check_name=SERVED_CURRENT, asset_key=key, passed=served == gold,
                             severity=AssetCheckSeverity.WARN,
                             metadata={"gold snapshot": str(gold), "served snapshot": str(served or "none")})]

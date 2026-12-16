"""Whether a serving run left the service behind its Gold, judged by one check every by-PNU bake lane carries
(coordinator 2026-12-10, W134); and whether a versions build found its base's input pins, judged by one check every
versions lane carries (root ADR-0624 addendum 2026-12-10, W129).

served_current: WARN when a serving run (a by-PNU bake) ended with the served packs reflecting another snapshot than the
Gold head it read, none included: a lane not cut over, or one whose publish left the service behind its Gold (the AWS
court-auction bake built its documents and failed at publish, and service kept the host's last pack: the Gold was fresh
and the served generation was not). The bake reports both in its outcome's summary (`findings`,
foundation_publisher_core::pipes::Findings, through Dagster Pipes), read from the lane's serving state it already reads.

base_pins_held: WARN when a versions build's inputs no longer held a pin its base commit recorded, so it built every
key instead of the changed ones (`lost_base_pins`): the run is right and only slower, but the pin was lost before the
maintenance job kept it (2026-12-10: a reconciler rebuild dropped and recreated silver.land_characteristic, and the
실거래 build read it at the old pin five times). The lane command (`run-gold-versions`, gold_versions_lane.rs) reports
it for every build, none lost from one that reads no base side.

heads_warm: WARN when a by-PNU bake published packs and the live hostname did not read some of their heads right after
the publish (root ADR-0154, 2026-12-15 addendum, W139d): those packs are served, and their first visitor reads the head
from R2 (the 2026-12-11 cold panel). The bake reports `heads_warmed` and `heads_unwarmed` in its findings, 0 and 0 from a
run that published no pack.

Only the bake's command reports served_current and heads_warm (COMMAND), and only the versions command base_pins_held
(VERSIONS_COMMAND), so only their lanes declare them: a check no run of a lane could judge would
stand there without a result (root ADR-0647, addendum 2026-12-11). A bake run that reports no Gold head (a waiting run)
judges nothing: the check is not judged (definitions.in_selection), as the step gives every check it was asked for. A failure is the lane's incident
(alerts.alarm_on_lane_incidents: one message per lane, one line when the check passes again), not the check alarm's.

The silences a run cannot report, as a lane that never ran, are alerts.py's too: a collector its beat's run did not
materialize (every collector's freshness, definitions.freshness_policy, and a sensor whose stored state a hand set
against its code, alerts.judge_drift, in the same incident sensor) and an asset behind its inputs past its window
(alerts.alarm_on_behind_assets).
"""

from dagster import AssetCheckResult, AssetCheckSeverity, AssetCheckSpec

SERVED_CURRENT = "served_current"
BASE_PINS_HELD = "base_pins_held"
HEADS_WARM = "heads_warm"
CHECKS = (SERVED_CURRENT, BASE_PINS_HELD, HEADS_WARM)
# The summary's entry a command reports them in.
SUMMARY_KEY = "findings"
# The command that reports them: the by-PNU bake's (by_pnu_bake_lane.rs, foundation_publisher_core::pipes::Findings).
COMMAND = "run-by-pnu-bake"
# The command that reports base_pins_held: every versions build's lane command (gold_versions_lane.rs).
VERSIONS_COMMAND = "run-gold-versions"


def specs(key, command):
    """The check of a lane's own asset `key` when the lane's `command` reports it: not blocking, as the packs it speaks
    of are already served, and a build that lost a pin built every key."""
    return [AssetCheckSpec(SERVED_CURRENT, asset=key, description=(
        "At the end of a serving run the served packs reflect the Gold head it read (findings.py).")),
        AssetCheckSpec(HEADS_WARM, asset=key, description=(
            "Every pack a serving run published had its head read through the live hostname right after the publish "
            "(findings.py)."))] * (command == COMMAND) + [
        AssetCheckSpec(BASE_PINS_HELD, asset=key, description=(
            "The versions build's inputs still held the pins its base commit recorded (findings.py)."))] * (
        command == VERSIONS_COMMAND)


def results(key, summary):
    """The check of `key` from the run's reported `summary`: none of a run that reports no Gold head it read."""
    found = (summary or {}).get(SUMMARY_KEY) if isinstance(summary, dict) else None
    if not isinstance(found, dict):
        return []
    results = []
    gold = found.get("gold_snapshot")
    if gold is not None:
        served = found.get("served_snapshot")
        results.append(AssetCheckResult(check_name=SERVED_CURRENT, asset_key=key, passed=served == gold,
                                        severity=AssetCheckSeverity.WARN,
                                        metadata={"gold snapshot": str(gold), "served snapshot": str(served or "none")}))
    warmed = found.get("heads_warmed")
    if warmed is not None:
        unwarmed = found.get("heads_unwarmed") or 0
        results.append(AssetCheckResult(check_name=HEADS_WARM, asset_key=key, passed=not unwarmed,
                                        severity=AssetCheckSeverity.WARN,
                                        metadata={"warmed": int(warmed), "not warmed": int(unwarmed)}))
    lost = found.get("lost_base_pins")
    if isinstance(lost, dict):
        results.append(AssetCheckResult(check_name=BASE_PINS_HELD, asset_key=key, passed=not lost,
                                        severity=AssetCheckSeverity.WARN,
                                        metadata={"lost base pins": ", ".join(f"{table}@{snapshot}" for table, snapshot
                                                                              in sorted(lost.items())) or "none"}))
    return results

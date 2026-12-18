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

first_sido_held: ERROR, blocking, when a takeover's first run, which bakes the one 시도 the R2 contract names alone
(by_pnu_serving_patches.takeover_first_sido, W129, owner 2026-12-16: never the whole country at once, and no person
starts it), baked no documents or withheld some. It publishes nothing either way; the bake keeps its generation as the
lane's progress only when it held, so the run after it bakes the rest and publishes, and a failed one leaves the next
run to bake that 시도 again. The bake reports `first_sido` in its findings, none from every other run.

served_edition_current: WARN when the newest parcel edition the source contract and its accepted objects hold has waited
unserved longer than the contract's readiness.max_served_lag_days, counted from the day the provider finished extracting
it (root ADR-0490 §7). The host's readiness job raised it as FoundationParcelServedEditionBehind until the host retired
(2026-12-17); the parcel edition collector (`collect-vworld-parcel-edition`, a daily beat) reports `edition_lag` in its
findings now, so no run is added for it. Promotion stays a reviewed change of `served_edition`.

served_matches_gold: WARN when an attended run that named a 시도 to verify (collect_lane.VERIFY_SIDO_TAG, the launch
check of what a screen reads) found a sampled document of that 시도 served otherwise than its Gold row renders, in the
packs or on the live hostname, or none to compare. The bake reports `served_vs_gold` in its findings
(verify-<lane>-served-against-gold), and so does the industrial-complex profile export (PROFILE_COMMAND: every current
complex of the 시도 in the served index with its Gold row's content, and a sample of its profiles live) and the search
index's sync (SEARCH_COMMAND: a sample of the place registry's current parcels of the 시도 asked of the public data API's
lookup, each leading to the place Gold gives it), none from a run that names no 시도.

Only the bake's command reports served_current, heads_warm and first_sido_held (COMMAND), the bake's, the profile
export's and the search sync's served_matches_gold (VERIFYING_COMMANDS), only the versions command
base_pins_held (VERSIONS_COMMAND) and only the edition collector served_edition_current (EDITION_COMMAND), so only their
lanes declare them: a check no run of a lane could judge would
stand there without a result (root ADR-0647, addendum 2026-12-11). A bake run that reports no Gold head (a waiting run)
judges nothing: the check is not judged (definitions.in_selection), as the step gives every check it was asked for. A failure is the lane's incident
(alerts.alarm_on_lane_incidents: one message per lane, one line when the check passes again), not the check alarm's.

The same incident sensor holds the silences a run cannot report, as a lane that never ran: a collector its beat's run
did not materialize (every collector's freshness, definitions.freshness_policy), a load behind its inputs for a day
(alerts.judge_behind) and a sensor whose stored state a hand set against its code (alerts.judge_drift).
"""

from dagster import AssetCheckResult, AssetCheckSeverity, AssetCheckSpec

import collect_lane

SERVED_CURRENT = "served_current"
BASE_PINS_HELD = "base_pins_held"
HEADS_WARM = "heads_warm"
FIRST_SIDO_HELD = "first_sido_held"
SERVED_EDITION_CURRENT = "served_edition_current"
SERVED_MATCHES_GOLD = "served_matches_gold"
CHECKS = (SERVED_CURRENT, BASE_PINS_HELD, HEADS_WARM, FIRST_SIDO_HELD, SERVED_EDITION_CURRENT, SERVED_MATCHES_GOLD)
# The summary's entry a command reports them in.
SUMMARY_KEY = "findings"
# The command that reports them: the by-PNU bake's (by_pnu_bake_lane.rs, foundation_publisher_core::pipes::Findings).
COMMAND = collect_lane.BAKE_COMMAND
# The command that reports base_pins_held: every versions build's lane command (gold_versions_lane.rs).
VERSIONS_COMMAND = "run-gold-versions"
# The command that reports served_edition_current: the parcel edition collector's (vworld_parcel_edition_collect.rs).
EDITION_COMMAND = "collect-vworld-parcel-edition"
# The command that reports served_matches_gold beside the bake: the industrial-complex profile export's
# (industrial_complex_gold_profile_export/verify.rs).
PROFILE_COMMAND = "export-industrial-complex-gold-profiles"
# And the data API's: the search index sync's (search_name_index_sync/verify.rs).
SEARCH_COMMAND = "sync-search-names"
VERIFYING_COMMANDS = (COMMAND, PROFILE_COMMAND, SEARCH_COMMAND)


def specs(key, command):
    """The check of a lane's own asset `key` when the lane's `command` reports it: not blocking, as the packs it speaks
    of are already served, and a build that lost a pin built every key; first_sido_held blocking, as nothing is
    served yet."""
    return [AssetCheckSpec(SERVED_CURRENT, asset=key, description=(
        "At the end of a serving run the served packs reflect the Gold head it read (findings.py).")),
        AssetCheckSpec(HEADS_WARM, asset=key, description=(
            "Every pack a serving run published had its head read through the live hostname right after the publish "
            "(findings.py).")),
        AssetCheckSpec(FIRST_SIDO_HELD, asset=key, blocking=True, description=(
            "A takeover's first run, which bakes one 시도 alone, baked documents and withheld none; only then does the "
            "next run bake the rest and publish (findings.py)."))] * (command == COMMAND) + [
        AssetCheckSpec(SERVED_MATCHES_GOLD, asset=key, description=(
            "What is served of the 시도 an attended run names, in storage and on the live hostname, is what its Gold "
            "rows give (findings.py)."))] * (command in VERIFYING_COMMANDS) + [
        AssetCheckSpec(BASE_PINS_HELD, asset=key, description=(
            "The versions build's inputs still held the pins its base commit recorded (findings.py)."))] * (
        command == VERSIONS_COMMAND) + [
        AssetCheckSpec(SERVED_EDITION_CURRENT, asset=key, description=(
            "The newest parcel edition has not waited unserved longer than the source contract allows "
            "(findings.py)."))] * (command == EDITION_COMMAND)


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
    first = found.get("first_sido")
    if isinstance(first, dict):
        results.append(AssetCheckResult(check_name=FIRST_SIDO_HELD, asset_key=key, passed=bool(first.get("held")),
                                        severity=AssetCheckSeverity.ERROR,
                                        metadata={"prefixes": ",".join(first.get("prefixes") or []),
                                                  "shards": int(first.get("shards") or 0),
                                                  "documents": int(first.get("documents") or 0),
                                                  "withheld": int(first.get("withheld") or 0)}))
    lag = found.get("edition_lag")
    if isinstance(lag, dict):
        results.append(AssetCheckResult(
            check_name=SERVED_EDITION_CURRENT, asset_key=key, severity=AssetCheckSeverity.WARN,
            passed=lag.get("newest") == lag.get("served") or int(lag["unserved_days"]) <= int(lag["max_unserved_days"]),
            metadata={"served": str(lag.get("served")), "newest": str(lag.get("newest")),
                      "unserved days": int(lag["unserved_days"]), "bound days": int(lag["max_unserved_days"])}))
    verified = found.get("served_vs_gold")
    if isinstance(verified, dict):
        results.append(AssetCheckResult(
            check_name=SERVED_MATCHES_GOLD, asset_key=key, passed=bool(verified.get("held")),
            severity=AssetCheckSeverity.WARN,
            metadata={"prefix": str(verified.get("prefix")), "gold snapshot": str(verified.get("gold_snapshot")),
                      "compared": int(verified.get("compared") or 0), "equal": int(verified.get("equal") or 0),
                      "live asked": int(verified.get("live_asked") or 0),
                      "live drifted": int(verified.get("live_drifted") or 0),
                      "live failed": int(verified.get("live_failed") or 0),
                      "differing": ", ".join(verified.get("differing") or []) or "none"}))
    lost = found.get("lost_base_pins")
    if isinstance(lost, dict):
        results.append(AssetCheckResult(check_name=BASE_PINS_HELD, asset_key=key, passed=not lost,
                                        severity=AssetCheckSeverity.WARN,
                                        metadata={"lost base pins": ", ".join(f"{table}@{snapshot}" for table, snapshot
                                                                              in sorted(lost.items())) or "none"}))
    return results

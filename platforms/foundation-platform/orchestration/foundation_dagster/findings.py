"""Whether a serving run left the service behind its Gold, judged by one check every by-PNU bake lane carries
(coordinator 2026-12-10, W134); and whether a versions build found its base's input pins, judged by one check every
versions lane carries.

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
the publish: those packs are served, and their first visitor reads the head
from R2 (the 2026-12-11 cold panel). The bake reports `heads_warmed` and `heads_unwarmed` in its findings, 0 and 0 from a
run that published no pack.

first_sido_held: ERROR, blocking, when a takeover's first 시도, the one the R2 contract names and the bake bakes alone
(by_pnu_serving_patches.takeover_first_sido, owner 2026-12-16: never the whole country at once, and no person starts
it), baked no documents or withheld some. The same run bakes the rest and publishes only when it held; a failed one
publishes nothing and leaves the next run to bake that 시도 again. The bake reports `first_sido` in its findings, none
from every other run.

served_matches_gold: WARN when an attended run that named a 시도 to verify (collect_lane.VERIFY_SIDO_TAG, the launch
check of what a screen reads) found a sampled document of that 시도 served otherwise than its Gold row renders, in the
packs or on the live hostname, or none to compare. The bake reports `served_vs_gold` in its findings
(verify-<lane>-served-against-gold), and so does the industrial-complex profile export (PROFILE_COMMAND: every current
complex of the 시도 in the served index with its Gold row's content, and a sample of its profiles live), none from a run
that names no 시도.

load_clean: ERROR, blocking, when a load in passes (LOAD_COMMANDS) could not take an object it owed (a file whose header
or rows its contract refuses, or that shrank past its bound) or loaded one a person must look at (an export whose lots
link below its bound); and when the broker roster's load (ROSTER_COMMAND)
found that its file left out much of a district at once, whose offices keep what the roster last said; and when a notice of
an industrial complex did not come (FACTS_COMMAND), whose row stays as it was, or a paper of a sale (PAPERS_COMMAND); and
when a versions build of a table cut into 시도 refused the rows of one (kind_versions_build `hold`). Every other object
of the run is loaded, and its tables are published, once their contracts hold, before the check fails the run
(load_specs; the gate that refused the object warns in the load step, lanes.past_what_it_left_out), so what reads them
starts (coordinator 2026-12-22: one bad file stopped every file of its lane). The load reports `to_see` in its findings,
{} from a clean run: each name (a file's slug) is in the alarm, sent again when another joins (alerts.NAMES), and its
reasons stand here, with what the readers of its table read meanwhile (KEPT).

load_on_time: WARN when a load in passes loaded an object that had waited past its window (the lane contract's
`silver_load.window_days`). It is loaded, so the run succeeds: ended failed, a run told of nothing to do hides one that
did leave a file out (coordinator 2026-12-26). The load reports `late` in its findings, apart from `to_see`: by source,
how many objects and since when the first was late. Lateness that began under the automation's pause is the pause's, as
the console's data status has it (data_status.pause): the check passes and its metadata still says it. It is not one of
CHECKS, whose failure is the lane's ("실패" in the console): the check alarm sends it (alerts.alarmed_checks).

values_read: WARN when a load of a source (VALUE_COMMANDS) found no value in more of the cells the source wrote in than
the loads before it did: a number or a day it could not read, whose cell the table leaves empty as if the source had
said nothing. The commits count them (the `row_account`'s `unread_values`), and the check holds each column to its own
past, kept in its metadata, by the share of the written cells: no number says how many are too many. The first load of
a column passes and shows its counts. The contract step judges it, and the check alarm sends it, naming the columns.

Only the bake's command reports served_current, heads_warm and first_sido_held (COMMAND), the bake's and the profile
export's served_matches_gold (VERIFYING_COMMANDS), only the versions command
base_pins_held (VERSIONS_COMMAND), so only their
lanes declare them: a check no run of a lane could judge would
stand there without a result. A bake run that reports no Gold head (a waiting run)
judges nothing: the check is not judged (definitions.in_selection), as the step gives every check it was asked for. A failure is the lane's incident
(alerts.alarm_on_lane_incidents: one message per lane, one line when the check passes again), not the check alarm's.

The same incident sensor holds the silences a run cannot report, as a lane that never ran: a collector its beat's run
did not materialize (every collector's freshness, definitions.freshness_policy), a load behind its inputs for a day
(alerts.judge_behind) and a sensor whose stored state a hand set against its code (alerts.judge_drift).
"""

import datetime
import math

from dagster import AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, MetadataValue

from foundation_dagster import acceptance_gates, collect_lane

SERVED_CURRENT = "served_current"
BASE_PINS_HELD = "base_pins_held"
HEADS_WARM = "heads_warm"
FIRST_SIDO_HELD = "first_sido_held"
SERVED_MATCHES_GOLD = "served_matches_gold"
LOAD_CLEAN = "load_clean"
KEPT = "what was left out keeps the rows its table held before, and the table's readers read those"
LOAD_ON_TIME = "load_on_time"
VALUES_READ = "values_read"
CHECKS = (SERVED_CURRENT, BASE_PINS_HELD, HEADS_WARM, FIRST_SIDO_HELD, SERVED_MATCHES_GOLD, LOAD_CLEAN)
# The summary's entry a command reports them in.
SUMMARY_KEY = "findings"
# The command that reports them: the by-PNU bake's (by_pnu_bake_lane.rs, foundation_publisher_core::pipes::Findings).
COMMAND = collect_lane.BAKE_COMMAND
# The command that reports base_pins_held: every versions build's lane command (gold_versions_lane.rs).
VERSIONS_COMMAND = collect_lane.VERSIONS_COMMAND
# The command that reports served_matches_gold beside the bake: the industrial-complex profile export's
# (industrial_complex_gold_profile_export/verify.rs).
VERIFYING_COMMANDS = collect_lane.VERIFYING_COMMANDS
PROFILE_COMMAND = VERIFYING_COMMANDS[1]
# The commands that report load_clean and load_on_time: every load of Bronze objects in passes (silver_load_lane.rs run_passes).
LOAD_COMMANDS = ("run-court-auction-silver", "run-data-go-kr-file-data-silver", "run-legal-dong-code-snapshot-silver",
                 "run-onbid-public-auction-silver", "run-rt-molit-real-transaction-silver")
# The broker roster's reports load_clean alone, whose names are the districts a cut file left out (real_estate_broker_lookup_load.rs).
ROSTER_COMMAND = "load-real-estate-broker-lookup"
# And the industrial complexes' document facts, whose names are the complexes a notice of did not come (complex_document_facts_lane.rs).
FACTS_COMMAND = "run-complex-document-facts"
# And the check of the sales' papers, whose names are the papers that did not come (media_paper_check_lane.rs).
PAPERS_COMMAND = "check-media-papers"
# The commands whose commits say what they read of a source's cells.
VALUE_COMMANDS = ("run-court-auction-silver", "run-data-go-kr-file-data-silver", "run-onbid-public-auction-silver",
                  "run-rt-molit-real-transaction-silver", "run-silver-refresh")
# The metadata key of the cells every load so far counted, which the next load is held to.
SO_FAR = "so far"
# The metadata key of the things a failed check found bad, by name (alerts.py reads it).
NAMES = "names"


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
            "A takeover's first 시도, baked alone, baked documents and withheld none; only then does the run bake the "
            "rest and publish (findings.py)."))] * (command == COMMAND) + [
        AssetCheckSpec(SERVED_MATCHES_GOLD, asset=key, description=(
            "What is served of the 시도 an attended run names, in storage and on the live hostname, is what its Gold "
            "rows give (findings.py)."))] * (command in VERIFYING_COMMANDS) + [
        AssetCheckSpec(BASE_PINS_HELD, asset=key, description=(
            "The versions build's inputs still held the pins its base commit recorded (findings.py)."))] * (
        command == VERSIONS_COMMAND)


def load_specs(key, command, cut=False):
    """load_clean of a lane whose `command` reports it, or whose table is `cut` into 시도, blocking, as a run that left a
    file (a 시도) out did not do its work, and load_on_time, not blocking, as what came late is loaded. They are
    the contract step's, not the load step's: a failed blocking check of the load step would keep the contract step
    from running, and the tables that did load would stand on their candidates, read by no one."""
    return [AssetCheckSpec(LOAD_CLEAN, asset=key, blocking=True, description=(
        "Every object the load owed is loaded, and none needs a person's look (findings.py)."))] * (
        cut or command in (*LOAD_COMMANDS, ROSTER_COMMAND, FACTS_COMMAND, PAPERS_COMMAND)) + [
        AssetCheckSpec(LOAD_ON_TIME, asset=key, description=(
            "No object the load loaded had waited past its window, but for the automation's pause (findings.py)."))] * (
        command in LOAD_COMMANDS)


def load_results(key, summary, pause=None):
    """load_clean and load_on_time from the load's reported `summary`, each only of a run that reported it. `pause`: when
    the automation's pause began and its sentence (data_status.pause), None when it runs."""
    found = (summary or {}).get(SUMMARY_KEY) if isinstance(summary, dict) else None
    to_see, late = (found.get("to_see"), found.get("late")) if isinstance(found, dict) else (None, None)
    refused = summary.get("held") if isinstance(summary, dict) else None
    if isinstance(refused, list):
        to_see = {f"시도 {each['sido']}": each["why"] for each in refused}
    results = [AssetCheckResult(
        check_name=LOAD_CLEAN, asset_key=key, passed=not to_see, severity=AssetCheckSeverity.ERROR,
        metadata={NAMES: ", ".join(sorted(to_see)), "reasons": MetadataValue.json(to_see), "readers": KEPT} if to_see else {},
    )] if isinstance(to_see, dict) else []
    if isinstance(late, dict):
        news = [source for source, waited in sorted(late.items())
                if pause is None or datetime.datetime.fromisoformat(waited["since"]).timestamp() < pause[0]]
        results.append(AssetCheckResult(
            check_name=LOAD_ON_TIME, asset_key=key, passed=not news, severity=AssetCheckSeverity.WARN,
            metadata={**({"late": MetadataValue.json(late)} if late else {}), **({NAMES: ", ".join(news)} if news else {}),
                      **({"the pause's": pause[1]} if late and pause is not None and not news else {})}))
    return results


def value_specs(key, command):
    """values_read of a lane whose `command` counts it, not blocking: the rows are the source's, one of their cells is
    empty."""
    return [AssetCheckSpec(VALUES_READ, asset=key, description=(
        "Of the cells the source wrote in, no column left a larger share without a value than its loads before "
        "(findings.py)."))] * (command in VALUE_COMMANDS)


def values_read(table, accounts, latest):
    """(table, check, passed, severity, metadata) of values_read, on `table`, a load's first: what the run's commits
    counted of each column (`accounts`, lanes.row_accounts), [cells written, cells without a value], against every load
    before (`latest`, lanes.latest_evaluations). One more cell of a kind already seen is chance, and so is the scatter
    of the share before it; a column that reads better than that is held to the better reading from then on."""
    now = {f"{each}.{column}": [cells["written"], cells["unread"]] for each, account in accounts.items()
           for column, cells in account.get("unread_values", {}).items()}
    before = latest([(table, VALUES_READ)]).get((table, VALUES_READ))
    so_far = dict(before[1].get(SO_FAR, {})) if before else {}
    sigmas, more = acceptance_gates.argument("parcel_source_resolution", "noise_sigmas"), []
    for column, (written, unread) in sorted(now.items()):
        had, lost = so_far.get(column, [0, 0])
        share = lost / had if had else 0
        chance = max(1, sigmas * math.sqrt(written * share * (1 - share))) if share else 0
        beyond = unread - written * share
        if had and beyond > chance:
            more.append(column)
        so_far[column] = [written, unread] if beyond < -chance else [had + written, lost + unread]
    return (table, VALUES_READ, not more, "WARN", {
        "cells written, without a value": MetadataValue.json(now), SO_FAR: MetadataValue.json(so_far),
        **({NAMES: ", ".join(more)} if more else {})})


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

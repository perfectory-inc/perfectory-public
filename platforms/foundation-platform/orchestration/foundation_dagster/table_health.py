"""The checks every Lakekeeper table carries after each load, whatever its source.

The owner's word of 2026-12-15 retired the old-against-new comparison (T17) as a gate: what AWS writes is the record.
In its place every table is held, after each load that changed it, to three checks its data contract declares
(scripts/catalog/render-data-contracts.py renders them from the lakehouse contract; contract_rules.py reads them):

- `contract_key_unique` (ODCS library metric `duplicateValues`): no two current rows share the contract's key, or, in
  a table that keeps every row tied as newest (`keep_ties`), no two current rows are the same row;
- `contract_rows_by_sido`: the current rows per 시도 (the first two digits of the table's code column, or the table
  as one group) against the check's previous evaluation, so a partial load that loses a 시도's rows is refused (the
  shrink guard `gold_unit_price_history_shrink` holds one Gold to, for every table); a 시도 the official code change
  table renumbered (전라남도·광주 to 12, 2026) is compared under its new code; and every group is held exactly to what
  the run's commits said became of the rows they read (`account_verdict`: the shared commit's `row_account`);
- `contract_resolution`: the rows the resolver placed (its identity column not null) and placed by an
  inferred method (`method_kind`), per group (`source` in its output), against the previous evaluation; in its output
  (`gold.place_link`) also each group's share of every outcome (the method that placed a row, or the reason none
  did: the method list's names) and a sample of its unplaced rows, shown, not judged;
- `rows_rejected`: the share of the rows the run read that each rule of the load rejected, against the previous
  evaluation (WARN).

The previous evaluation is Dagster's own (the check's metadata in its event log; no second store), as
place_identity_checks.py first read it. Every number is the acceptance gates' list's: `table_key_unique`,
`table_rows_by_sido`, `parcel_source_resolution`. Plain Python: the quality job runs it on the AWS code location
(scripts/ops/data-quality-check.py, from aws/collect_lane.contract_checks) and the host's checks import it.
"""

import json
import math
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from foundation_dagster import acceptance_gates

KEY = "table_key_unique"
ROWS = "table_rows_by_sido"
RESOLUTION = "parcel_source_resolution"
REJECTED = "table_rows_rejected"
# The reasons of a row account that are no rejection by a rule of the load (row_account.rs `Reason`'s own names).
NOT_A_REJECTION = ("unresolved_pnu", "duplicate_key", "blank_line", "outside_edition", "older_than_current")
# The group of a table with no code column, and of a row whose code is empty.
WHOLE = "all"
NONE = "none"
# The method kind of a place the resolver inferred (`official` or `inferred`).
INFERRED = "inferred"
# Duplicated keys named in a failure. acceptance-gates: a sample size of a message, not a bound.
SAMPLE = 5


def severity(gate):
    """ERROR for a gate that refuses (its check blocks what reads the table), WARN for one that only shows."""
    return "ERROR" if acceptance_gates.blocking(gate) else "WARN"


def quoted(column):
    return '"' + column.replace('"', '""') + '"'


def group_of(column):
    """The SQL of a row's group: the 시도 of its code column, or the whole table."""
    return f"coalesce(nullif(substr({quoted(column)}, 1, 2), ''), '{NONE}')" if column else f"'{WHOLE}'"


def rows_sql(spec, current):
    """Current rows per group of `current` (a FROM item)."""
    return f"SELECT {group_of(spec.get('property'))} AS grp, count(*) AS n FROM {current} GROUP BY 1"


def key_sql(spec, current):
    """(duplicated keys, their rows, up to SAMPLE of them as text) of `current`."""
    columns = ", ".join(quoted(column) for column in spec["properties"])
    named = " || '|' || ".join(f"coalesce(CAST({quoted(column)} AS VARCHAR), '')" for column in spec["properties"][:4])
    return (f"SELECT count(*) AS keys, coalesce(sum(n), 0) AS rows, "
            f"CAST(to_json(list(k ORDER BY n DESC, k)[1:{SAMPLE}]) AS VARCHAR) AS sample FROM "
            f"(SELECT {named} AS k, count(*) AS n FROM {current} GROUP BY {columns} HAVING count(*) > 1)")


def resolution_sql(spec, current):
    """Per group: rows, rows placed, rows placed by an inferred method; with the spec's `method`, `reason` and `key`
    columns also the rows of each outcome (`outcomes`, JSON) and up to SAMPLE unplaced keys (`unplaced_sample`)."""
    group = f"coalesce(CAST({quoted(spec['group'])} AS VARCHAR), '{NONE}')" if spec.get("group") else f"'{WHOLE}'"
    # count(*) FILTER, not count_if: DuckDB's count_if over a group of NULLs only is NULL, not 0.
    estimated = f"count(*) FILTER (WHERE {quoted(spec['estimated'])} = '{INFERRED}')" if spec.get("estimated") else "0"
    outcomes = ""
    if spec.get("method"):
        method, reason, key = (quoted(spec[name]) for name in ("method", "reason", "key"))
        outcomes = (f", CAST(to_json(histogram(coalesce('method:' || {method}, 'reason:' || coalesce({reason}, '{NONE}'))))"
                    f" AS VARCHAR) AS outcomes, CAST(to_json(coalesce(min({key}, {SAMPLE}) FILTER "
                    f"(WHERE {quoted(spec['identity'])} IS NULL), [])) AS VARCHAR) AS unplaced_sample")
    return (f"SELECT {group} AS grp, count(*) AS n, count({quoted(spec['identity'])}) AS resolved, "
            f"{estimated} AS estimated{outcomes} FROM {current} GROUP BY 1")


MOVES_SQL = ("SELECT DISTINCT substr(old_code, 1, 2) AS old, substr(new_code, 1, 2) AS new FROM {source} "
             "WHERE kind = 'pair' AND substr(old_code, 1, 2) <> substr(new_code, 1, 2)")


def moves(rows):
    """{old 시도: new 시도} of the code change table's pairs (MOVES_SQL), where an old 시도 moved to one new one only."""
    found = {}
    for row in rows:
        found.setdefault(row["old"], set()).add(row["new"])
    return {old: next(iter(new)) for old, new in found.items() if len(new) == 1}


def renumber(previous, now, renumbered):
    """`previous` with a 시도 that is gone now and that the code change table moved to one new one counted under it."""
    before = dict(previous or {})
    for old, new in renumbered.items():
        if old in before and old not in now:
            before[new] = before.get(new, 0) + before.pop(old)
    return before


def account_verdict(now, before, account, prop):
    """(passed, findings) of the rows per group `now` against what the run's commits said became of the rows they read
    (`account`, the `row_account` the shared commit records on the table's materialization, foundation_publisher_core
    lakehouse_data_commit::row_account; {} for a table the run did not commit): every group must hold exactly
    `before − replaced + read − Σ dropped`, `before` its rows at the previous evaluation (all replaced when the account
    replaces the whole table; none when the run's first commit found the table empty), and a group the account does not
    name its rows of before. Any difference fails: there
    is no threshold (owner rule, coordinator 2026-12-16)."""
    groups = account.get("groups") or {}
    whole = bool(account.get("whole"))
    dropped = {}
    for flow in groups.values():
        for reason, rows in flow["dropped"].items():
            dropped[reason] = dropped.get(reason, 0) + rows
    findings = {"row_account": json.dumps(account, sort_keys=True, ensure_ascii=False),
                "dropped_by_reason": json.dumps(dropped, sort_keys=True)}
    if groups and account.get("property") != prop:
        findings["unexplained"] = f"the account counts by {account.get('property')!r}, the table's 시도 is {prop!r}"
        return False, findings
    expected = {} if whole or account.get("from_empty") else dict(before)
    for group, flow in groups.items():
        kept = flow["read"] - sum(flow["dropped"].values())
        expected[group] = kept if whole else expected.get(group, 0) - flow["replaced"] + kept
    unexplained = {group: [expected.get(group, 0), now.get(group, 0)] for group in sorted(set(expected) | set(now))
                   if expected.get(group, 0) != now.get(group, 0)}
    findings["unexplained_groups"] = json.dumps(unexplained, sort_keys=True)
    return not unexplained, findings


def rejected_verdict(account, previous):
    """(passed, findings) of the share of the rows a run read (`account`, account_verdict's) that each rule of the load
    rejected, against `previous`, the shares by rule this check last recorded (None at the first): a rule grew when it
    rejected more rows than the gate's floor and a share over the gate's growth of its last one. A run that read nothing
    keeps the last shares."""
    groups = (account.get("groups") or {}).values()
    read, rejected = sum(flow["read"] for flow in groups), {}
    for flow in groups:
        for reason, rows in flow["dropped"].items():
            if reason not in NOT_A_REJECTION and rows:
                rejected[reason] = rejected.get(reason, 0) + rows
    if not read:
        return True, {"read": 0, **({"shares": json.dumps(previous, sort_keys=True)} if previous is not None else {})}
    shares = {reason: rows / read for reason, rows in rejected.items()}
    growth, floor = acceptance_gates.threshold(REJECTED, "share_growth"), acceptance_gates.argument(REJECTED, "floor_rows")
    grew = {} if previous is None else {
        reason: [previous.get(reason, 0), share] for reason, share in shares.items()
        if rejected[reason] > floor and not (previous.get(reason) and growth.admits(share / previous[reason]))}
    return not grew, {"read": read, "rejected": json.dumps(rejected, sort_keys=True),
                      "shares": json.dumps(shares, sort_keys=True),
                      **({"names": ", ".join(sorted(grew)), "grew": json.dumps(grew, sort_keys=True)} if grew else {})}


def rows_verdict(now, previous, renumbered, account=None, prop=None):
    """(passed, findings) of the rows per group `now` against `previous` (None at the first evaluation): a group that
    lost more rows than the gate admits fails. A 시도 that is gone now and that the code change table moved to one new
    one (`renumbered`) counts under the new one. With `account` (a Lakekeeper table's load, from the Dagster
    instance), every group is also held to it exactly (`account_verdict`), from the second evaluation on, or from the
    first when the load replaced the whole table or started from an empty one (its rows before are then none)."""
    findings = {"rows": sum(now.values()), "groups": len(now), "rows_by_group": json.dumps(now, sort_keys=True)}
    held = True
    if account is not None and previous is None and not (account.get("whole") or account.get("from_empty")):
        # The rows before the load are the previous evaluation's: at the first one they are unknown, and this one is
        # the baseline the next load is held to (2026-12-18: silver.industrial_complex, first judged after a load that
        # replaced 1,436 of 1,442 rows, failed every 시도 against a before of nothing).
        findings["account_not_held"] = "first evaluation: no rows before the load to hold its account to"
    elif account is not None:
        held, found = account_verdict(now, renumber(previous, now, renumbered), account, prop)
        findings.update(found)
    if not previous:
        return held, findings
    before = renumber(previous, now, renumbered)
    share = acceptance_gates.threshold(ROWS, "group_shrink_share")
    floor = acceptance_gates.argument(ROWS, "shrink_floor_rows")
    shrunk = {group: [rows, now.get(group, 0)] for group, rows in sorted(before.items())
              if rows - now.get(group, 0) > floor and not share.admits((rows - now.get(group, 0)) / rows)}
    findings.update(previous_rows=sum(before.values()), shrunk_groups=json.dumps(shrunk, sort_keys=True))
    return held and not shrunk, findings


def key_verdict(keys, rows, sample):
    passed = acceptance_gates.threshold(KEY, "duplicated_keys").admits(keys)
    return passed, {"duplicated_keys": keys, "duplicated_rows": rows, "sample": sample or "[]"}



def noise_bound(added, previous_share):
    """Newly unresolved rows the added rows explain as chance, at the previous rate."""
    spread = math.sqrt(max(added, 0) * previous_share * (1 - previous_share))
    return max(acceptance_gates.argument(RESOLUTION, "newly_unresolved_floor"),
               acceptance_gates.argument(RESOLUTION, "noise_sigmas") * spread)


def judge(now, previous):
    """(passed, findings) of one evaluation (rows, resolved) against the previous one or None: the resolved share fell
    by the gate's drop or more, or more rows became unresolved than the added rows explain at the previous rate."""
    rows, resolved = now
    share = resolved / rows if rows else 0.0
    findings = {"rows": rows, "resolved": resolved, "resolved_share": round(share, 4)}
    if previous is None or not previous[0]:
        return True, findings
    before_rows, before_resolved = previous
    before_share = before_resolved / before_rows
    added = rows - before_rows
    # Rows unresolved now beyond those the previous unresolved and the added rows at its rate explain.
    newly = (rows - resolved) - (before_rows - before_resolved) - max(added, 0) * (1 - before_share)
    findings.update(previous_rows=before_rows, previous_resolved=before_resolved,
                    previous_share=round(before_share, 4), newly_unresolved=round(newly),
                    noise_bound=round(noise_bound(added, before_share)))
    dropped = not acceptance_gates.threshold(RESOLUTION, "resolved_share_drop").admits(before_share - share)
    return not (dropped or newly > noise_bound(added, before_share)), findings


def resolution_verdict(now, previous, outcomes=None):
    """(passed, findings) of {group: [rows, resolved, estimated]} against the previous evaluation's (None at the first):
    each group judged as `judge` does, and its inferred share may not rise past the gate's bound. `outcomes`
    ({group: ({outcome: rows}, unplaced sample)}, from `resolution_sql`'s outcome columns) is shown as each group's
    share of every outcome and its sample; it judges nothing (the coordinator 2026-12-18: measured first, a bound
    against a baseline later)."""
    rise = acceptance_gates.threshold(RESOLUTION, "estimated_share_rise")
    failed = {}
    for group, (rows, resolved, estimated) in sorted(now.items()):
        before = (previous or {}).get(group)
        passed, found = judge((rows, resolved), tuple(before[:2]) if before else None)
        if before and rows and before[0] and not rise.admits(estimated / rows - before[2] / before[0]):
            passed, found = False, {**found, "estimated": estimated, "previous_estimated": before[2]}
        if not passed:
            failed[group] = found
    rows = sum(value[0] for value in now.values())
    findings = {"rows": rows, "resolved": sum(value[1] for value in now.values()),
                "estimated": sum(value[2] for value in now.values()),
                "resolution_by_group": json.dumps(now, sort_keys=True),
                "failed_groups": json.dumps(failed, sort_keys=True, ensure_ascii=False)}
    if outcomes:
        findings["outcome_shares_by_group"] = json.dumps(
            {group: {outcome: round(n / now[group][0], 4) for outcome, n in counts.items()}
             for group, (counts, _) in outcomes.items() if now[group][0]}, sort_keys=True)
        findings["unplaced_sample_by_group"] = json.dumps(
            {group: sample for group, (_, sample) in outcomes.items() if sample}, sort_keys=True, ensure_ascii=False)
    return not failed, findings

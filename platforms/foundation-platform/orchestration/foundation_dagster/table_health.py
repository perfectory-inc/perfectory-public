"""The checks every Lakekeeper table carries after each load, whatever its source.

The owner's word of 2026-12-15 retired the old-against-new comparison (T17) as a gate: what AWS writes is the record.
In its place every table is held, after each load that changed it, to three checks its data contract declares
(scripts/catalog/render-data-contracts.py renders them from the lakehouse contract; contract_rules.py reads them):

- `contract_key_unique` (ODCS library metric `duplicateValues`): no two current rows share the contract's key, or, in
  a table that keeps every row tied as newest (`keep_ties`), no two current rows are the same row;
- `contract_rows_by_sido`: the current rows per 시도 (the first two digits of the table's code column, or the table
  as one group) against the check's previous evaluation, so a partial load that loses a 시도's rows is refused; a 시도 the official code change
  table renumbered (전라남도·광주 to 12, 2026) is compared under its new code; and every group is held exactly to what
  the run's commits said became of the rows they read (`account_verdict`: the shared commit's `row_account`);
- `contract_resolution`: the rows the resolver placed (its identity column not null) and placed by an
  inferred method (`method_kind`), per group (`source` in its output), against the previous evaluation.

The previous evaluation is Dagster's own (the check's metadata in its event log; no second store), as
place_identity_checks.py first read it. Every number is the acceptance gates' list's: `table_key_unique`,
`table_rows_by_sido`, `parcel_source_resolution`. contract_judge.check_table_health runs them.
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
# The gate the publisher itself judges, commit by commit and before a rebuild is served (lakehouse-candidate-publish).
GUARD = "gold_row_loss"
# The group of a table with no code column, and of a row whose code is empty.
WHOLE = "all"
NONE = "none"
# The method kind of a place the resolver inferred (`official` or `inferred`).
INFERRED = "inferred"
# Duplicated keys named in a failure. A sample size of a message, not a bound.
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
    # Grouped by the key's hash first: a key of every column held whole takes about 150 bytes a row on the task's disk
    # (20 million rows: 3.0 GB, and none by the hash). Equal keys share a hash, and the keys themselves decide.
    repeated = (f"(SELECT * FROM {current} WHERE hash({columns}) IN "
                f"(SELECT hash({columns}) FROM {current} GROUP BY 1 HAVING count(*) > 1))")
    return (f"SELECT count(*) AS keys, coalesce(sum(n), 0) AS rows, "
            f"CAST(to_json(list(k ORDER BY n DESC, k)[1:{SAMPLE}]) AS VARCHAR) AS sample FROM "
            f"(SELECT {named} AS k, count(*) AS n FROM {repeated} GROUP BY {columns} HAVING count(*) > 1)")


def resolution_sql(spec, current):
    """Per group: rows, rows placed, rows placed by an inferred method."""
    group = f"coalesce(CAST({quoted(spec['group'])} AS VARCHAR), '{NONE}')" if spec.get("group") else f"'{WHOLE}'"
    # count(*) FILTER, not count_if: DuckDB's count_if over a group of NULLs only is NULL, not 0.
    estimated = f"count(*) FILTER (WHERE {quoted(spec['estimated'])} = '{INFERRED}')" if spec.get("estimated") else "0"
    return (f"SELECT {group} AS grp, count(*) AS n, count({quoted(spec['identity'])}) AS resolved, "
            f"{estimated} AS estimated FROM {current} GROUP BY 1")


MOVES_SQL = ("SELECT substr(old_code, 1, 2) AS old, substr(new_code, 1, 2) AS new, "
             "bool_or(substr(old_code, 3) = '00000000') AS whole FROM {source} "
             "WHERE kind = 'pair' AND substr(old_code, 1, 2) <> substr(new_code, 1, 2) GROUP BY 1, 2")


def moves(rows):
    """{old 시도: (new 시도, whole)} of the code change table's pairs (MOVES_SQL): `whole` when the 시도's own code was
    renumbered into one new one, else where its parts moved to one new one only (군위 left 경북, which stands)."""
    found = {}
    for row in rows:
        found.setdefault(row["old"], {})[row["new"]] = row["whole"]
    moved = {}
    for old, into in found.items():
        whole = [new for new, own in into.items() if own]
        if len(whole) == 1:
            moved[old] = (whole[0], True)
        elif len(into) == 1:
            moved[old] = (next(iter(into)), False)
    return moved


def renumber(groups, moved):
    """`groups` ({시도: rows}, or an account's {시도: flow}) with each 시도 of `moved` ({old: new}) added to its new one."""
    found = {}
    for group, value in groups.items():
        new = moved.get(group, group)
        found[new] = added(found[new], value) if new in found else value
    return found


def added(one, other):
    """The sum of two counts, or of two objects of counts, name by name."""
    if not isinstance(one, dict):
        return one + other
    return {name: added(one[name], other[name]) if name in one and name in other else one.get(name, other.get(name))
            for name in {**one, **other}}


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


def rows_verdict(now, previous, renumbered, account=None, prop=None, counted_at=None, guarded=False):
    """(passed, findings) of the rows per group `now` against `previous` (None at the first evaluation): a group that
    lost more rows than the gate admits fails. A 시도 the code change table renumbered (`renumbered`, moves) counts under
    its new one before, now and in the account, however many of its rows still carry the old code; one whose parts alone
    moved does so once it is gone. With `account` (a Lakekeeper table's load, from the Dagster
    instance), every group is also held to it exactly (`account_verdict`), from the second evaluation on, or from the
    first when the load replaced the whole table or started from an empty one (its rows before are then none).
    `counted_at` is the snapshot `previous` counted: one the account's `from_snapshots` do not name is not the rows the
    load started from (a load between them was not judged), so this evaluation is the baseline again and the lost rows
    are still held to the gate. Not those of a table whose publisher holds each commit to the rows it had, and its rebuild
    to the rows served once every 시도 is built (`guarded`, the gate GUARD): the first 시도 of a rebuild are no loss."""
    findings = {"rows": sum(now.values()), "groups": len(now), "rows_by_group": json.dumps(now, sort_keys=True)}
    held = True
    moved = {old: new for old, (new, whole) in renumbered.items() if whole or old not in now}
    now, before = renumber(now, moved), renumber(previous or {}, moved)
    if account is not None and previous is None and not (account.get("whole") or account.get("from_empty")):
        # The rows before the load are the previous evaluation's: at the first one they are unknown, and this one is
        # the baseline the next load is held to (2026-12-18: silver.industrial_complex, first judged after a load that
        # replaced 1,436 of 1,442 rows, failed every 시도 against a before of nothing).
        findings["account_not_held"] = "first evaluation: no rows before the load to hold its account to"
    elif (account and account.get("from_snapshots") and not account.get("whole")
            and counted_at not in account["from_snapshots"]):
        # 2026-12-22: no check followed the Gold versions builds' commits since 12-18 (their child told the run nothing
        # of them), so the last evaluation of each such table counts rows from before loads nobody judged.
        findings["account_not_held"] = f"the last evaluation counted snapshot {counted_at}, not what the load started from"
    elif account is not None:
        account = {**account, "groups": renumber(account.get("groups") or {}, moved)}
        held, found = account_verdict(now, before, account, prop)
        findings.update(found)
    if not previous or (guarded and account and counted_at not in (account.get("from_snapshots") or [])):
        return held, findings
    share = acceptance_gates.threshold(ROWS, "group_shrink_share")
    floor = acceptance_gates.argument(ROWS, "shrink_floor_rows")
    lost = {group: rows - now.get(group, 0) for group, rows in sorted(before.items())}
    if NONE in lost:
        # A row whose place was found leaves the rows without one for its 시도: only what the table lost is lost.
        lost[NONE] = min(lost[NONE], sum(before.values()) - sum(now.values()))
    shrunk = {group: [before[group], now.get(group, 0)] for group, rows in lost.items()
              if rows > floor and not share.admits(rows / before[group])}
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


def resolution_verdict(now, previous):
    """(passed, findings) of {group: [rows, resolved, estimated]} against the previous evaluation's (None at the first):
    each group judged as `judge` does, and its inferred share may not rise past the gate's bound."""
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
    return not failed, findings

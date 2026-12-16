"""The checks every Lakekeeper table carries after each load, whatever its source (root ADR-0609 addendum 2026-12-15).

The owner's word of 2026-12-15 retired the old-against-new comparison (T17) as a gate: what AWS writes is the record.
In its place every table is held, after each load that changed it, to three checks its data contract declares
(scripts/catalog/render-data-contracts.py renders them from the lakehouse contract; contract_rules.py reads them):

- `contract_key_unique` (ODCS library metric `duplicateValues`): no two current rows share the contract's key, or, in
  a table that keeps every row tied as newest (`keep_ties`), no two current rows are the same row;
- `contract_rows_by_sido`: the current rows per 시도 (the first two digits of the table's code column, or the table
  as one group) against the check's previous evaluation, so a partial load that loses a 시도's rows is refused (the
  shrink guard `gold_unit_price_history_shrink` holds one Gold to, for every table); a 시도 the official code change
  table renumbered (전라남도·광주 to 12, 2026) is compared under its new code; where the table's lane reads Lakekeeper
  tables, each 시도's rows are also held to the input's (`input_of` below): its ratio to the input may not fall
  against the check's previous ratio, so a load that did not follow its input is refused too;
- `contract_resolution`: the rows the ADR-0646 resolver placed (its identity column not null) and placed by an
  inferred method (`method_kind`), per group (`source` in its output), against the previous evaluation.

The previous evaluation is Dagster's own (the check's metadata in its event log; no second store), as
place_identity_checks.py first read it. Every number is the acceptance gates' list's (root ADR-0647): `table_key_unique`,
`table_rows_by_sido`, `parcel_source_resolution`. Plain Python: the quality job runs it on the AWS code location
(scripts/ops/data-quality-check.py, from aws/collect_lane.contract_checks) and the host's checks import it.
"""

import json
import math
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "infra" / "lakehouse" / "spark" / "jobs"))
import acceptance_gates  # noqa: E402

KEY = "table_key_unique"
ROWS = "table_rows_by_sido"
RESOLUTION = "parcel_source_resolution"
# The group of a table with no code column, and of a row whose code is empty.
WHOLE = "all"
NONE = "none"
# The method kind of a place the resolver inferred (root ADR-0646 §2: `official` or `inferred`).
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
    """Per group: rows, rows placed, rows placed by an inferred method."""
    group = f"coalesce(CAST({quoted(spec['group'])} AS VARCHAR), '{NONE}')" if spec.get("group") else f"'{WHOLE}'"
    estimated = f"count_if({quoted(spec['estimated'])} = '{INFERRED}')" if spec.get("estimated") else "0"
    return (f"SELECT {group} AS grp, count(*) AS n, count({quoted(spec['identity'])}) AS resolved, "
            f"{estimated} AS estimated FROM {current} GROUP BY 1")


MOVES_SQL = ("SELECT DISTINCT substr(old_code, 1, 2) AS old, substr(new_code, 1, 2) AS new FROM {source} "
             "WHERE kind = 'pair' AND substr(old_code, 1, 2) <> substr(new_code, 1, 2)")


def moves(rows):
    """{old 시도: new 시도} of the code change table's pairs (MOVES_SQL), where an old 시도 moved to one new one only."""
    found = {}
    for row in rows:
        found.setdefault(row["old"], set()).add(row["new"])
    return {old: next(iter(new)) for old, new in found.items() if len(new) == 1}


def rows_verdict(now, previous, renumbered, inputs=None, previous_inputs=None):
    """(passed, findings) of the rows per group `now` against `previous` (None at the first evaluation): a group that
    lost more rows than the gate admits fails. A 시도 that is gone now and that the code change table moved to one new
    one (`renumbered`) counts under the new one. With `inputs` ({input table: {group: rows}}, from the Dagster
    instance), each group is also held to each input (`input_verdict`, against `previous_inputs`)."""
    findings = {"rows": sum(now.values()), "groups": len(now), "rows_by_group": json.dumps(now, sort_keys=True)}
    held = True
    if inputs:
        failed, found = input_verdict(now, inputs, previous_inputs)
        findings.update(found)
        held = not failed
    if not previous:
        return held, findings
    before = dict(previous)
    for old, new in renumbered.items():
        if old in before and old not in now:
            before[new] = before.get(new, 0) + before.pop(old)
    share = acceptance_gates.threshold(ROWS, "group_shrink_share")
    floor = acceptance_gates.argument(ROWS, "shrink_floor_rows")
    shrunk = {group: [rows, now.get(group, 0)] for group, rows in sorted(before.items())
              if rows - now.get(group, 0) > floor and not share.admits((rows - now.get(group, 0)) / rows)}
    findings.update(previous_rows=sum(before.values()), shrunk_groups=json.dumps(shrunk, sort_keys=True))
    return held and not shrunk, findings


def input_of(groups, rows):
    """An input's rows per 시도 as the Dagster instance holds them: its own rows check's `rows_by_group` (JSON, or None)
    and its latest materialization's `current_records` (the shared data commit's, or None); {} when it has neither."""
    if groups:
        return json.loads(groups) if isinstance(groups, str) else dict(groups)
    return {WHOLE: int(rows)} if rows is not None else {}


def ratios(now, inputs):
    """{input: {group: rows now per input row}}: per 시도 where both the table and the input count 시도, else the
    whole table against the whole input. An input of no rows gives none."""
    found = {}
    for name, counted in sorted(inputs.items()):
        by_sido = set(now) - {WHOLE} and set(counted) - {WHOLE}
        pairs = ({group: (now.get(group, 0), rows) for group, rows in counted.items()} if by_sido
                 else {WHOLE: (sum(now.values()), sum(counted.values()))})
        found[name] = {group: [mine, rows] for group, (mine, rows) in sorted(pairs.items()) if rows}
    return found


def input_verdict(now, inputs, previous):
    """(failed, findings) of the rows per group `now` against each input's (`inputs`: {input: {group: rows}}) and the
    previous evaluation's ratios to them (`previous`, its `input_rows_by_group`, or None): a group whose ratio fell
    by more than the gate admits, and that lost more rows than its floor against what the previous ratio gives, fails.
    A group or an input the previous evaluation did not count is the baseline of the next."""
    drop = acceptance_gates.threshold(ROWS, "input_ratio_drop")
    floor = acceptance_gates.argument(ROWS, "shrink_floor_rows")
    counted = ratios(now, inputs)
    failed = {}
    for name, groups in counted.items():
        for group, (mine, rows) in groups.items():
            before = ((previous or {}).get(name) or {}).get(group)
            if not before or not before[1] or not before[0]:
                continue
            was = before[0] / before[1]
            expected = was * rows
            if expected - mine > floor and not drop.admits((was - mine / rows) / was):
                failed.setdefault(name, {})[group] = {"rows": mine, "input_rows": rows, "expected": round(expected),
                                                      "previous": before}
    return failed, {"input_rows_by_group": json.dumps(counted, sort_keys=True),
                    "input_shrunk_groups": json.dumps(failed, sort_keys=True)}


def key_verdict(keys, rows, sample):
    passed = acceptance_gates.threshold(KEY, "duplicated_keys").admits(keys)
    return passed, {"duplicated_keys": keys, "duplicated_rows": rows, "sample": sample or "[]"}


def key_severity(findings, previous):
    """The severity of a failed key check: the gate's (ERROR, it blocks) when the table shares more keys than at its
    previous evaluation, a clean one sharing none; WARN when the keys it shares were there already, at its first
    evaluation or since (coordinator 2026-12-16: ERROR where the first verdict is clean). So a load that adds a
    duplicate is refused, and a table that came with ties shows them without stopping what reads it, by the verdicts
    alone: no list of tables."""
    before = (previous[1] if previous else {}).get("duplicated_keys")
    if before is None or int(findings["duplicated_keys"]) <= int(before):
        return "WARN"
    return severity(KEY)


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
    return not failed, {"rows": rows, "resolved": sum(value[1] for value in now.values()),
                        "estimated": sum(value[2] for value in now.values()),
                        "resolution_by_group": json.dumps(now, sort_keys=True),
                        "failed_groups": json.dumps(failed, sort_keys=True, ensure_ascii=False)}

"""Judges the data contracts of the tables a load lane wrote: each machine rule's verdict, as its asset check's.

A lane's contract step (collect_lane.contract_checks) reads each contract file's rules (contract_rules.py) and runs
them on the lakehouse with the publisher's DuckDB (`lakehouse-query`), each table read at its `main` snapshot:

- schema (superset, `contract_columns_present`): every column the contract names must exist in the
  physical table. Every contract that names a column has this rule.
- allowed values (`contract_allowed_values_<column>`, `invalidValues` with validValues): rows whose
  value is present and not in the contract's validValues are counted; any such row fails the rule.
- region codes paired (`contract_region_codes_paired`, every Silver contract with a `pnu` column): rows
  whose PNU is under a 법정동 code the newest full table (`silver.legal_dong_code`) holds only
  as abolished and the change table (`silver.legal_dong_code_change`) has no pair for are counted;
  any such row fails the rule. A Gold reader translates a code only through a pair, so such a row
  reaches no served parcel: 전북's demolitions (45, abolished 2024-01) were in Silver and in no Gold
  while the change table held the changes of 2026 only (measured 2026-11-25). It is judged at the 동·리
  code, not the 시군구: a split 시군구 has no pair of its own and is covered by its 동's. The rule only
  reports (WARN): Silver keeps the source's PNU as of its own date, and a row under a code no pair carries
  is the bridge's to place, unplaced while the registry does not know its code (`registry_pending`). So the
  count is reported under that reason, and a history source (demolitions back to 2003) does not stop
  its own load.
- the checks every table carries: key, rows per 시도, resolution (table_health.py).

One publisher run describes every contract's table (its `main` snapshot, and its current schema's
columns: a column added after the newest snapshot exists); a second counts the tables whose snapshot or
rules changed, at the snapshot the first read, so a count is always of the snapshot its result records.
A table whose snapshot and rules are those of its newest evaluation in Dagster is not counted again (a full
scan of an unchanged table answers the same); that evaluation stands: a failure stays one until the data or
the rule changes. Rules written as text are not run and are not reported: nothing pretends to have checked
them. A table the lakehouse does not hold yet gets no verdict here.
"""

import hashlib
import json
import pathlib
import sys
import tempfile

import yaml

from foundation_dagster import acceptance_gates, table_health
from foundation_dagster.contract_rules import (COLUMNS_PRESENT, KEY_UNIQUE, PNU, REGION_CODES_PAIRED, RESOLUTION,
                                               ROWS_BY_SIDO, allowed_values_check, has_region_rule, health_rules,
                                               is_allowed_values)

# The tables the region rule reads the codes from: the full table of every code, current and
# abolished, and the one record of code changes.
CODE_SNAPSHOT_TABLE = "silver.legal_dong_code"
CODE_CHANGE_TABLE = "silver.legal_dong_code_change"
# Codes named in a result (the ones with the most rows), and tables counted per publisher run.
REGION_CODES_NAMED = 10
REGION_TABLES_PER_RUN = 8


class NotCounted(Exception):
    """A query the publisher answered with an error, or not at all: the same question meets the same answer."""


def lakehouse(queries, run):
    """One answer per query, in order: {table, snapshot_id, rows, absent?, error?, held?}. `queries` are
    (table, sql reading `{source}`, snapshot id or None). `run(lines, arguments)` runs the publisher's
    `lakehouse-query` with `arguments`: `--answers` names the file it answers in (answers_file.rs), read here alone.
    Its stdout and stderr are its log (its tracing, DuckDB's Metrics lines) and go to the step's log as they are
    (2026-12-16: five lanes' contract steps took a Metrics line for an answer). It fails only when a service it calls
    did not answer (a query's error is in its answer), and the step's RetryPolicy runs it again."""
    if not queries:
        return []
    lines = [json.dumps({"table": table, "sql": sql, **({"snapshot_id": snapshot} if snapshot else {})})
             for table, sql, snapshot in queries]
    with tempfile.TemporaryDirectory(prefix="lakehouse-query-") as scratch:
        path = pathlib.Path(scratch) / "answers.jsonl"
        run(lines, ["--answers", str(path)])
        answered = path.read_text(encoding="utf-8")
    answers = [json.loads(line) for line in answered.splitlines() if line.strip()]
    if len(answers) != len(queries):
        raise NotCounted(f"the publisher answered {len(answers)} of {len(queries)} queries")
    return answers


def rules_fingerprint(fields, allowed):
    """Which rules a count answered: the fields and their allowed values, order-free."""
    rules = sorted((field, sorted(allowed[field])) for field in fields)
    return hashlib.sha256(json.dumps(rules, ensure_ascii=False).encode()).hexdigest()[:16]


def unchanged_results(table, fields, snapshot, rules, latest):
    """{field: (passed, metadata)} when every field's newest evaluation counted this snapshot under
    these rules, else None."""
    if snapshot is None:
        return None
    found = {}
    for field in fields:
        result = latest.get((table, allowed_values_check(field)))
        if result is None or result[1].get("snapshot_id") != snapshot or result[1].get("rules") != rules:
            return None
        found[field] = result
    return found


def quote(value):
    return "'" + str(value).replace("'", "''") + "'"


def contract_of(path):
    """(contract, its table, `namespace.name`) of a contract file."""
    contract = yaml.safe_load(path.read_text(encoding="utf-8"))
    (table,) = contract["schema"]
    return contract, table, table["physicalName"]


def allowed_values(table):
    return {
        prop["name"]: rule["arguments"]["validValues"]
        for prop in table.get("properties") or []
        for rule in prop.get("quality") or []
        if is_allowed_values(rule)
    }


def unpaired_abolished_codes(read):
    """{code: abolished date} of every code the newest full table holds only as abolished and the
    change table pairs with no code, or None when either table is not there yet."""
    snapshot, changes = read([
        (CODE_SNAPSHOT_TABLE,
         "SELECT region_cd, max(abolished_date) AS abolished_date FROM {source} "
         "WHERE snapshot_date = (SELECT max(snapshot_date) FROM {source}) "
         "GROUP BY region_cd HAVING count_if(status = '존재') = 0", None),
        (CODE_CHANGE_TABLE, "SELECT DISTINCT old_code FROM {source} WHERE kind = 'pair'", None),
    ])
    for answer in (snapshot, changes):
        if answer.get("error"):
            raise NotCounted(f"{answer['table']} could not be read: {answer['error']}")
    if snapshot.get("absent") or changes.get("absent"):
        return None
    paired = {row["old_code"] for row in changes["rows"]}
    return {row["region_cd"]: row["abolished_date"] or "" for row in snapshot["rows"]
            if row["region_cd"] not in paired}


def region_sql(codes):
    """Rows of `{source}` per unpaired abolished code its PNUs are under."""
    return (f"SELECT substr({PNU}, 1, 10) AS code, count(*) AS n FROM {{source}} "
            f"WHERE substr({PNU}, 1, 10) IN ({', '.join(quote(code) for code in sorted(codes))}) GROUP BY 1")


# What the bridge says of a row under a code no pair carries (`unresolved_reason`): the registry does
# not know its code yet. The region rule reports its rows under this reason.
UNPLACED_REASON = "registry_pending"


def check_region_codes(paths, read, latest, publish):
    """The region rule of every Silver contract keyed by `pnu`: its table counted at its `main`
    snapshot unless the newest evaluation counted that snapshot against the same codes. It only reports
    (WARN): its rows are the bridge's unplaced rows (`UNPLACED_REASON`), not a reason to stop a load."""
    ruled = [(contract, physical) for contract, table, physical in map(contract_of, paths) if has_region_rule(table)]
    if not ruled:
        return
    codes = unpaired_abolished_codes(read)
    if codes is None:
        print("contract: the 법정동 code tables are not in the lakehouse yet; the region rule is not run",
              file=sys.stderr)
        return
    # Which codes a count answered: a pair appended or a code abolished changes it, and counts again.
    rules = hashlib.sha256("\n".join(sorted(codes)).encode()).hexdigest()[:16]
    described = read([(physical, "DESCRIBE {table}", None) for _, physical in ruled])
    previous_of = latest([(physical, REGION_CODES_PAIRED) for _, physical in ruled])
    counted = []
    for (contract, physical), answer in zip(ruled, described, strict=True):
        if answer.get("absent"):
            continue
        if answer.get("error"):
            raise NotCounted(f"{physical} could not be described: {answer['error']}")
        snapshot = answer["snapshot_id"]
        previous = previous_of.get((physical, REGION_CODES_PAIRED))
        if (snapshot is not None and previous is not None and previous[1].get("snapshot_id") == str(snapshot)
                and previous[1].get("rules") == rules):
            passed, values = previous
            publish(physical, REGION_CODES_PAIRED, passed, "WARN", values)
        else:
            counted.append((contract, physical, snapshot))
    sql = region_sql(codes) if codes else None
    for start in range(0, len(counted), REGION_TABLES_PER_RUN):
        batch = counted[start:start + REGION_TABLES_PER_RUN]
        # No unpaired abolished code: nothing to count, every table passes.
        answers = (read([(physical, sql, snapshot) for _, physical, snapshot in batch]) if sql
                   else [{"rows": []} for _ in batch])
        for (contract, physical, snapshot), answer in zip(batch, answers, strict=True):
            if answer.get("error"):
                raise NotCounted(f"{physical} could not be counted: {answer['error']}")
            found = sorted(((int(row["n"]), row["code"]) for row in answer["rows"]), reverse=True)
            rows = sum(n for n, _ in found)
            named = ",".join(f"{code}({codes[code] or '-'}):{n}" for n, code in found[:REGION_CODES_NAMED])
            publish(physical, REGION_CODES_PAIRED, not found, "WARN",
                    {"contract": contract["id"], "unplaced_reason": UNPLACED_REASON,
                     "unpaired_rows": rows, "unpaired_codes": len(found),
                     "codes": named or "none", "snapshot_id": "none" if snapshot is None else str(snapshot),
                     "rules": rules})


def count_sql(fields, allowed):
    """Rows, and per field the present values outside the allowed ones, of `{source}`."""
    counts = ", ".join(
        f"count_if({field} IS NOT NULL AND {field} NOT IN ({', '.join(quote(v) for v in allowed[field])})) AS f{index}"
        for index, field in enumerate(fields)
    )
    return f"SELECT count(*) AS total, {counts} FROM {{source}}"


def check_contracts(paths, read, latest, publish):
    """Every contract in `paths` with a machine rule in its file: described in one read, its changed
    allowed-values rules counted in a second, each result published as its check's evaluation."""
    ruled = []
    for path in paths:
        contract, table, physical = contract_of(path)
        columns = {prop["name"] for prop in table.get("properties") or []}
        allowed = allowed_values(table)
        if not columns and not allowed:
            continue
        ruled.append((contract, physical, columns, allowed))

    # The table's current schema (`{table}`), and the snapshot a count then pins to.
    described = read([(physical, "DESCRIBE {table}", None) for _, physical, _, _ in ruled])
    # Each allowed-values rule's newest evaluation, for the unchanged-table skip.
    previous_of = latest([(physical, allowed_values_check(field))
                          for _, physical, _, allowed in ruled for field in sorted(allowed)])
    counted = []
    for (contract, physical, columns, allowed), answer in zip(ruled, described, strict=True):
        if answer.get("absent"):
            continue
        if answer.get("error"):
            raise NotCounted(f"{physical} could not be described: {answer['error']}")
        present = {row["column_name"] for row in answer["rows"]}
        snapshot = answer["snapshot_id"]
        # The results record the snapshot as text.
        snapshot_text = str(snapshot) if snapshot is not None else None
        fields = sorted(allowed)
        rules = rules_fingerprint(fields, allowed) if fields else None
        previous = unchanged_results(physical, fields, snapshot_text, rules, previous_of) if fields else None
        if previous is not None:
            for field in fields:
                passed, values = previous[field]
                publish(physical, allowed_values_check(field), passed, "ERROR", values)
        elif fields:
            counted.append((contract, physical, snapshot, fields, rules, count_sql(fields, allowed)))

        if columns:
            missing = sorted(columns - present)
            publish(physical, COLUMNS_PRESENT, not missing, "ERROR",
                    {"contract": contract["id"], "missing_columns": ",".join(missing) or "none",
                     "snapshot_id": "none" if snapshot is None else str(snapshot)})

    answers = read([(physical, sql, snapshot) for _, physical, snapshot, _, _, sql in counted])
    for (contract, physical, snapshot, fields, rules, _), answer in zip(counted, answers, strict=True):
        if answer.get("error") or len(answer.get("rows") or []) != 1:
            raise NotCounted(f"{physical} could not be counted: {answer.get('error') or 'no row'}")
        (row,) = answer["rows"]
        rows = int(row["total"])
        for index, field in enumerate(fields):
            bad = int(row[f"f{index}"])
            publish(physical, allowed_values_check(field), bad == 0, "ERROR",
                    {"contract": contract["id"], "field": field, "rows": rows, "invalid_rows": bad,
                     "snapshot_id": "none" if snapshot is None else str(snapshot), "rules": rules})


# The gate each table check is held to (table_health.py).
HEALTH_GATES = {KEY_UNIQUE: table_health.KEY, ROWS_BY_SIDO: table_health.ROWS, RESOLUTION: table_health.RESOLUTION}
# The contract's custom property that holds the table's current rows (render-data-contracts.py).
CURRENT_ROWS = "currentRowsSql"


def current_rows_of(contract):
    """The FROM item of the table's current rows: the publisher's `{current}` (its current table: never
    its history ranked in its place), or the table itself when it keeps no versions per key."""
    ruled = any(item["property"] == CURRENT_ROWS for item in contract.get("customProperties") or [])
    return "{current}" if ruled else "{source}"


# The metadata label of the current-row rule a table check counted under (the contract's `currentRowsSql`, hashed).
CURRENT_RULE = "current_rule"


def current_rule(contract):
    """The digest of the table's current-row rule, "none" for a table that keeps no versions per key: counts made under
    another rule are of other rows (2026-12-20: silver.industrial_complex_notice_detail, counted 12-16 under a version
    order without the commit time, held 760 re-derived copies as current that the current table rightly does not)."""
    rule = next((item["value"] for item in contract.get("customProperties") or [] if item["property"] == CURRENT_ROWS),
                None)
    return "none" if rule is None else hashlib.sha256(rule.encode()).hexdigest()[:16]


# A check whose table's current table is not built yet (the answer's `held`): judged nothing, as a load
# Dagster holds (lanes.HELD); alerts.NOT_JUDGED in its metadata raises no alarm.
NOT_JUDGED = "not run"
HELD = "held"


def health_sql(check, spec, current):
    return {KEY_UNIQUE: table_health.key_sql, ROWS_BY_SIDO: table_health.rows_sql,
            RESOLUTION: table_health.resolution_sql}[check](spec, current)


def previous_groups(previous, label):
    """The groups the previous evaluation counted (its metadata's `label`, JSON), or None."""
    if previous is None or label not in previous[1]:
        return None
    return json.loads(previous[1][label])


def health_verdict(check, rows, previous, renumbered, account=None, prop=None, guarded=False):
    """(passed, findings) of one table check's answer `rows`; `account` is what the run's commits of the table said
    became of the rows they read, which the rows check holds the table to (table_health.account_verdict)."""
    if check == KEY_UNIQUE:
        (row,) = rows
        return table_health.key_verdict(int(row["keys"]), int(row["rows"]), row["sample"])
    if check == ROWS_BY_SIDO:
        return table_health.rows_verdict({row["grp"]: int(row["n"]) for row in rows},
                                         previous_groups(previous, "rows_by_group"), renumbered, account, prop,
                                         counted_at=previous[1].get("snapshot_id") if previous else None, guarded=guarded)
    return table_health.resolution_verdict(
        {row["grp"]: [int(row["n"]), int(row["resolved"]), int(row["estimated"])] for row in rows},
        previous_groups(previous, "resolution_by_group"))


# The finding of a rows check that passed on the counts a person accepted for this run (collect_lane.ACCEPTED_ROWS_TAG).
ACCEPTED = "accepted_rows"


def accept_rows(passed, findings, counts):
    """The rows verdict of a run whose launcher accepted `counts` (rows before, rows now) of the table: a refusal passes
    when they are the counts found, and stands with both when they are not. A verdict that passed needs no word."""
    if passed or counts is None:
        return passed, findings
    found = [findings.get("previous_rows"), findings["rows"]]
    return found == list(counts), {**findings, ACCEPTED: json.dumps({"accepted": counts, "found": found})}


def refusal(lane, table, check, metadata):
    """One line of why `check` refused `table`: the rule, the rows, and for the rows check how a person accepts them."""
    if check == COLUMNS_PRESENT:
        return f"{table} {check}: missing columns {metadata.get('missing_columns', '?').replace(',', ' ')}"
    if check == KEY_UNIQUE:
        return f"{table} {check}: {metadata.get('duplicated_rows', '?')} rows share {metadata.get('duplicated_keys', '?')} keys"
    if check == ROWS_BY_SIDO:
        before, now = metadata.get("previous_rows"), metadata.get("rows")
        line = f"{table} {check}: {'no published version' if before is None else f'{before} rows'} -> {now} rows"
        return line if before is None else (
            f"{line}; if that is right: launch-run lane {lane} rows {json.dumps({table: [before, now]})}")
    return f"{table} {check}: {metadata.get('invalid_rows', metadata.get('reason', '?'))} rows"


def check_table_health(paths, read, latest, publish, accounts=None, accepted=None):
    """The checks every table in `paths` carries (its contract's table-level rules, table_health.py), at its `main`
    snapshot; each against its newest evaluation, which stands again when it counted this snapshot under the same rule.
    A 시도 the code change table renumbered is compared under its new code; when that table is not readable here, a gone
    시도 fails and says so.

    `accounts(table)` gives what the run's commits of a Lakekeeper table said became of the rows they read (the shared
    commit's `row_account`, from the Dagster instance; {} for a table the run did not commit): the rows check holds the
    table to it exactly. `accepted`: {table: the rows before and now its run's launcher accepted} (accept_rows)."""
    ruled = [(contract, physical, health_rules(table)) for contract, table, physical in map(contract_of, paths)]
    ruled = [item for item in ruled if item[2]]
    if not ruled:
        return
    described = read([(physical, "DESCRIBE {table}", None) for _, physical, _ in ruled])
    previous_of = latest([(physical, check) for _, physical, rules in ruled for check in rules])
    counted = []
    for (contract, physical, rules), answer in zip(ruled, described, strict=True):
        if answer.get("absent"):
            continue
        if answer.get("error"):
            raise NotCounted(f"{physical} could not be described: {answer['error']}")
        snapshot = answer["snapshot_id"]
        rule = current_rule(contract)
        for check, spec in rules.items():
            fingerprint = hashlib.sha256(json.dumps(spec, sort_keys=True).encode()).hexdigest()[:16]
            previous = previous_of.get((physical, check))
            if previous is not None and previous[1].get(CURRENT_RULE, rule) != rule:
                # Its counts are of the rows another rule chose: this evaluation is the baseline again.
                previous = None
            severity = table_health.severity(HEALTH_GATES[check])
            # A run's account of the rows is evidence the last count did not have: the rows check counts again.
            accounted = check == ROWS_BY_SIDO and accounts is not None and bool(accounts(physical))
            if (snapshot is not None and previous is not None and previous[1].get("snapshot_id") == str(snapshot)
                    and previous[1].get("rules") == fingerprint and not accounted):
                passed, values = previous
                publish(physical, check, passed, severity, {**values, CURRENT_RULE: rule})
                continue
            counted.append((contract, physical, snapshot, check, spec, fingerprint, rule, previous, severity,
                            health_sql(check, spec, current_rows_of(contract))))
    renumbered, renumbering = {}, "read"
    if any(item[3] == ROWS_BY_SIDO for item in counted):
        (changes,) = read([(CODE_CHANGE_TABLE, table_health.MOVES_SQL, None)])
        if changes.get("error") or changes.get("absent"):
            renumbering = f"not read: {changes.get('error') or 'absent'}"
        else:
            renumbered = table_health.moves(changes["rows"])
    for start in range(0, len(counted), REGION_TABLES_PER_RUN):
        batch = counted[start:start + REGION_TABLES_PER_RUN]
        answers = read([(physical, sql, snapshot) for _, physical, snapshot, *_, sql in batch])
        for (contract, physical, snapshot, check, spec, fingerprint, rule, previous, severity, _), answer in zip(
                batch, answers, strict=True):
            if answer.get("error"):
                raise NotCounted(f"{physical} could not be counted for {check}: {answer['error']}")
            if answer.get(HELD):
                publish(physical, check, False, "WARN", {"contract": contract["id"], NOT_JUDGED: answer[HELD],
                                                         HELD: answer[HELD]})
                continue
            passed, findings = health_verdict(check, answer["rows"], previous, renumbered,
                                              accounts(physical) if accounts else None, spec.get("property"),
                                              guarded=physical in acceptance_gates.tables(table_health.GUARD))
            if check == ROWS_BY_SIDO:
                findings["renumbering"] = renumbering
                passed, findings = accept_rows(passed, findings, (accepted or {}).get(physical))
            publish(physical, check, passed, severity,
                    {"contract": contract["id"], **findings, "acceptance_gate": HEALTH_GATES[check],
                     "snapshot_id": "none" if snapshot is None else str(snapshot), "rules": fingerprint,
                     CURRENT_RULE: rule})

"""What a person asks of named tables as they stand: `contract_check_job` (prod-check launch-run; contract contract_check).

- `tables` alone: their data contract checks. A lane's contract step judges a table only after a load that changed it, so
  rows published by a run that skipped the step were never judged, and no later run judges them until they change. This
  run asks the same checks (collect_lane.contract_checks) of the table's `main` and records each verdict as the table's
  own check, where its next load finds it.
- `tables` and `questions`: DuckDB's own SELECTs over `lakehouse.<namespace>.<name>` of those tables. Their text comes
  with the run and stands in no file here, so a question is no release (the publisher's lakehouse_ask.rs locks DuckDB to
  the tables named). With `keep`, a name, their answers stay as Parquet files of the work store until its lifecycle takes
  them, and the log says how many rows each has; a question reads one as `kept('<name>/<number of its question>')`, and
  so what a lane left under the same prefix. With `served`, names of the datasets customers read
  (crates/technical/foundation-serving-files), a question reads their files as `served."<dataset>"`, or as
  `served."<dataset>/<start>"` those of the keys that begin so: of the edition being built, or of the one in service
  while none is. `tables` may be left out then.
- `compare`: two editions of a table, as COMPARED names them, held key against key: how many rows say otherwise in each
  column of the data contract. `where` keeps the rows of one area.

It reads as the checks' reader principal, which selects every declared table and writes none. An answer is lines of the
run's log, which a person reads through prod-check logs-query: counts and codes, never a row's own number, name or
address (`told`). It is an op's job and no run of a lane's assets: it settles nothing and starts no lane."""

import json
import os
import pathlib
import re
import subprocess
import tempfile
from functools import partial

from foundation_dagster import collect_lane, contract_rules, deals_comparison

NAME = "contract_check"
OP = f"{NAME}_judge"
ASKING = ("tables", "questions", "keep", "served", "compare", "where")
KEPT = re.compile(r"[a-z0-9][a-z0-9-]{0,40}")
SERVED = re.compile(r"[a-z]+(-[a-z]+)*(/[0-9a-f-]+)?")
# An edition of a table: what its readers read, or what it held at a snapshot (a rebuild's, before it is published).
COMPARED = re.compile(r"([a-z0-9_]+\.[a-z0-9_]+)(?:@(\d+))?")
# The texts an answer may hold: a name the question gave, a code of up to five digits, a day. A lot's number, a person's
# and a place's are none of them.
PLAIN = re.compile(r"(?!.*\d{6})[A-Za-z][A-Za-z0-9_. ]{0,63}|\d{0,5}|\d{4}-\d\d-\d\d( [\d:.+]+)?")
LOT_NUMBER = 10**18  # The least of nineteen digits, a lot number read as a number.


def writers():
    """{table: the lane that writes it} of every table a contract step judges."""
    return {table: job_id for job_id, lane in collect_lane.contract()["collect"]["lanes"].items()
            for table in collect_lane.judged_tables(job_id, lane)}


def named(values, known, what):
    """`values`, sorted, once it is a list of names among `known`."""
    if not isinstance(values, list) or not values or not all(isinstance(each, str) for each in values) \
            or not set(values) <= set(known):
        raise ValueError(f"tables is a list of tables {what}")
    return sorted(set(values))


def run_config(lane, args):
    """launch-run's run config of a run of this job, else empty; ValueError when it asks for nothing this job answers, or
    another lane is given what is this job's alone."""
    given = set(ASKING) & set(args)
    if lane != NAME:
        if given:
            raise ValueError(f"{', '.join(sorted(given))}: for {NAME} alone")
        return {}
    if given in ({"compare"}, {"compare", "where"}):
        tables, question = comparison(args["compare"], args.get("where", "TRUE"))
        asked = {"tables": tables, "questions": [question]}
    elif "questions" in given and given <= {"tables", "questions", "keep", "served"}:
        questions = args["questions"]
        if not isinstance(questions, list) or not questions or not all(isinstance(each, str) and each.strip() for each in questions):
            raise ValueError("questions is a list of SELECTs")
        asked = {"questions": questions, "tables": [] if "tables" not in args else named(
            args["tables"], collect_lane.lakekeeper_declaration()["tables"], "the catalog declares")}
        if "keep" in given:
            if not isinstance(args["keep"], str) or not KEPT.fullmatch(args["keep"]):
                raise ValueError("keep is a name of small letters, digits and hyphens")
            asked["keep"] = args["keep"]
        if "served" in given:
            if not isinstance(args["served"], list) or not all(isinstance(each, str) and SERVED.fullmatch(each) for each in args["served"]):
                raise ValueError("served is a list of datasets, each its name or its name/the start of its keys")
            asked["served"] = args["served"]
    elif given == {"tables"}:
        asked = {"tables": named(args["tables"], writers(), "with a data contract that a lane writes")}
    else:
        raise ValueError(f"{NAME} takes tables, or questions with or without tables, keep and served, or compare with or without where")
    return {"ops": {OP: {"config": asked}}}


def comparison(sides, where):
    """(the tables read, the question) of two editions held key against key: how many rows each has, how many keys one
    has and the other lacks, and of the keys both have, how many say otherwise in each column both contracts name.
    `where` is over the columns of either and holds of every version of a key or of none (a lot number, a code)."""
    named_sides = [COMPARED.fullmatch(side) if isinstance(side, str) else None for side in sides] if isinstance(sides, list) else []
    contracts = contract_rules.contracts(collect_lane.CONTRACTS)
    if len(named_sides) != 2 or not all(side and side[1] in contracts for side in named_sides) or not isinstance(where, str):
        raise ValueError("compare is two tables with a data contract, each its name or its name@snapshot, and where a condition")
    keys, columns, tables, rows = [], [], [], []
    for side in named_sides:
        table, snapshot = side.groups()
        contract = contracts[table]
        rule = contract_rules.health_rules(contract["schema"][0]).get(contract_rules.KEY_UNIQUE)
        if rule is None:
            raise ValueError(f"the data contract of {table} names no key")
        keys.append(rule["properties"])
        columns.append([name for name, *_ in contract_rules.columns(contract)])
        current = contract_rules.current_rows(contract)
        # Its readers read the current table a versioned table keeps; at a snapshot its contract's rule finds them.
        source = f"{table}__current" if current and not snapshot else table
        tables.append(source)
        source = f"(SELECT * FROM lakehouse.{source} AT (VERSION => {snapshot}))" if snapshot else f"lakehouse.{source}"
        rule = current if current and snapshot else "SELECT {columns} FROM {source} WHERE {filter}"
        rows.append(rule.replace("{columns}", "*").replace("{source}", source).replace("{filter}", f"({where})"))
    if keys[0] != keys[1]:
        raise ValueError(f"the two are keyed by {keys[0]} and {keys[1]}")
    on = " AND ".join(f'a."{key}" = b."{key}"' for key in keys[0])
    both = [name for name in columns[0] if name in columns[1] and name not in keys[0]]
    lacking = f'"{keys[0][0]}" IS NULL'
    counted = [f"count(*) FILTER (WHERE NOT a.{lacking}) AS first_rows", f"count(*) FILTER (WHERE NOT b.{lacking}) AS second_rows",
               f"count(*) FILTER (WHERE b.{lacking}) AS only_in_first", f"count(*) FILTER (WHERE a.{lacking}) AS only_in_second",
               *(f'count(*) FILTER (WHERE NOT a.{lacking} AND NOT b.{lacking} AND a."{name}" IS DISTINCT FROM b."{name}")'
                 f' AS "differs.{name}"' for name in both)]
    return sorted(set(tables)), (f"SELECT {', '.join(counted)} FROM ({rows[0]}) AS a FULL JOIN ({rows[1]}) AS b ON {on}")


def told(value):
    """Whether the run's log may hold `value` of an answer: numbers, the names the question gave and plain codes."""
    if isinstance(value, dict):
        return all(told(name) and told(each) for name, each in value.items())
    if isinstance(value, list):
        return all(map(told, value))
    if isinstance(value, str):
        return PLAIN.fullmatch(value) is not None
    return value is None or abs(value) < LOT_NUMBER


def lines(answers):
    """(what the log says of each answer, a row a line; why one said nothing) of the publisher's `answers`."""
    kept, refused = [], []
    for number, answer in enumerate(answers, 1):
        if error := answer.get("error"):
            # What DuckDB says of a value it refused is the value.
            error = re.sub(r"'[^']*'|\"[^\"]*\"|\d{5,}", "…", error)[:600]
        elif not told(answer["rows"]):
            error = "the answer holds more than numbers, codes and names given with AS: count the rows, not name them"
        if error:
            refused.append(f"question {number}: {error}")
        else:
            kept += [{"question": number, **row} for row in answer["rows"]] or [{"question": number, "rows": 0}]
    return kept, refused


def ask(tables, questions, platform, parameters, keep=None, principal=None, program=None, served=()):
    """The publisher's answers to `questions` of `tables` and of the files `served` names, read as `principal` (the checks'
    reader), kept under `keep`."""
    program = program or os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
    with tempfile.TemporaryDirectory(prefix=f"{NAME}-") as work:
        answers = pathlib.Path(work) / "answers.jsonl"
        subprocess.run([program, "lakehouse-ask", "--answers", str(answers)], text=True, check=True,
                       input=json.dumps({"tables": tables, "questions": questions, "rows": platform[NAME]["answer_rows"],
                                         "folder": platform[NAME]["kept_prefix"], "keep": keep, "served": list(served)}),
                       env=collect_lane.unblank({
                           **os.environ, **collect_lane.engine_log_environment(),
                           **collect_lane.run_catalog_client(parameters, principal or platform["checks"]["catalog_principal"]),
                           collect_lane.env_name("WORK_BUCKET"): platform["collect"]["work_store"]["bucket"],
                           collect_lane.env_name("WORK_REGION"): platform["region"],
                           collect_lane.env_name("LAKEHOUSE_QUERY_WORK"): work}))
        return [json.loads(line) for line in answers.read_text(encoding="utf-8").splitlines()]


def run_tags(platform):
    return collect_lane.task_tags(platform, platform[NAME]["size"], NAME, platform[NAME]["role"])


def contract_check_job(platform, latest_of):
    """The job; `latest_of` is lanes.latest_evaluations."""
    from dagster import AssetCheckEvaluation, AssetCheckSeverity, AssetKey, Field, job, op

    from foundation_dagster import contract_judge

    def judge(context, tables, parameters):
        """Why each table refused by its checks was."""
        writer, refused = writers(), []
        for table in tables:
            # The one question whose text is longer than a run can bring.
            once = deals_comparison.ONCE.get(table)
            try:
                found = collect_lane.contract_checks(writer[table], [table], parameters, latest_of(context.instance),
                                                     settings=collect_lane.engine_log_environment(),
                                                     principal=platform["checks"]["catalog_principal"],
                                                     beside=once and partial(once, log=context.log.info))
            except (contract_judge.NotCounted, subprocess.CalledProcessError) as error:
                # The next table is judged all the same, and the run fails at its end.
                refused.append(f"{table}: {error}")
                continue
            if not found:
                refused.append(f"{table}: the catalog has no such table")
            for _, check, passed, severity, metadata in found:
                context.instance.report_runless_asset_event(AssetCheckEvaluation(
                    asset_key=AssetKey(["iceberg", *table.split(".")]), check_name=check, passed=passed,
                    severity=AssetCheckSeverity(severity), metadata=metadata))
                # The line a person reads through prod-check logs-query.
                context.log.info(f"{NAME}: " + json.dumps({"table": table, "check": check, "passed": passed,
                                                           "severity": severity, **metadata}, ensure_ascii=False))
                if not passed and severity == AssetCheckSeverity.ERROR.value:
                    refused.append(contract_judge.refusal(writer[table], table, check, metadata))
        return refused

    @op(name=OP, pool=NAME, config_schema={"tables": [str], "questions": Field([str], is_required=False),
                                                    "keep": Field(str, is_required=False),
                                                    "served": Field([str], is_required=False)})
    def judge_or_ask(context):
        import boto3

        parameters = boto3.client("ssm", region_name=platform["region"])
        tables, questions = context.op_config["tables"], context.op_config.get("questions")
        if questions:
            kept, refused = lines(ask(tables, questions, platform, parameters, context.op_config.get("keep"),
                                      served=context.op_config.get("served", ())))
            for line in kept:
                context.log.info(f"{NAME}: " + json.dumps(line, ensure_ascii=False))
        else:
            refused = judge(context, tables, parameters)
        if refused:
            raise collect_lane.deterministic_failure(context, "; ".join(refused))

    @job(name=f"{NAME}_job", run_tags=run_tags(platform),
         description="Judges the named tables by their data contracts as they stand, or answers a question of them, by hand; writes no row.")
    def asked():
        judge_or_ask()

    return asked

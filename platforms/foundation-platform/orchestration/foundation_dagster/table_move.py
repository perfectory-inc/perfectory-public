"""The lakehouse tables' one move to the catalog at AWS Glue, by hand (prod-check launch-run's `tables`; contract
table_move).

`table_move_job` copies the named tables' files to the bucket Glue's tables live in and registers each table there by the
metadata file the catalog in use names now. The bucket has the old one's name, so every address in that file stays right
(lakehouse_table_copy.rs), and the table's snapshots, branches and tags are there as they are. Asked again it sends the
files written since and sets each entry to the newer file: until a deployment switches the lanes the catalog in use holds
the truth, and what a trial wrote at Glue is let go. `table_move_reshape` writes the files of a table there again in the
table's own order (spark_maintenance.py `reshape`), and `table_move_reconcile` asks of the tables there, ahead of its
day, what the deployment that switches the lanes asks of them first (lakehouse_catalog_reconcile.rs).

Glue answers for a table from its own entry and writes a commit's next metadata file itself, so both are held to the file
the table was registered by: its answer at once, and what it has written when a later run finds the entry moved on.

It goes with its command, its role and its contract block in the deployment that switches the lanes."""

import base64
import gzip
import json
import os
import pathlib
import re
import subprocess
import tempfile

from foundation_dagster import collect_lane, maintenance

NAME = "table_move"
# {the last word of a job's name: its op}. In one repository no op may have a job's name.
OPS = {"job": f"{NAME}_copy", "reshape": f"{NAME}_change", "reconcile": f"{NAME}_rehearsal"}
EVERY = "all"
CURRENT = "__current"
# How the name ends that a table is registered under beside its own, for a trial of its change.
TRIAL = re.compile(r"(silver|gold)\.[a-z0-9_]+_smoke")
WRITES_CHECK = "silver.catalog_writes_check_smoke"
NAMING = collect_lane.PLATFORM_ROOT / "config" / "naming.contract.json"
# The parts of the metadata the old catalog may say otherwise than its file does: when it answered, and its own log.
OLD_CATALOGS_OWN = {"last-updated-ms", "metadata-log"}
# Glue's word for each of Iceberg's types the tables hold, as Iceberg's own Glue catalog writes them.
HIVE = {"boolean": "boolean", "int": "int", "long": "bigint", "double": "double", "date": "date", "timestamp": "timestamp",
        "timestamptz": "timestamp", "string": "string", "binary": "binary"}
# What a commit of rows changes of a table's metadata, beside the snapshots it adds: where `main` and a run's candidate
# stand, and what our writer notes of the rows.
MOVES = re.compile(r"current-snapshot-id|refs\.(main|candidate-.+)|properties\.foundation\..+")


def placed(words, platform):
    """{a name at Glue: the table it is} of a run's words: `all`, every declared table but those that stay, or tables, each
    `<table>` or, for a trial of its change, `<table>=<namespace>.<name>_smoke`; ValueError for any other word. A table the
    naming contract names anew has its new name there, and so has its current table."""
    moving = set(collect_lane.lakekeeper_declaration()["tables"]) - set(platform[NAME]["stays"])
    renamed = json.loads(NAMING.read_text(encoding="utf-8"))["renames"]["tables"]
    found = {}
    for word in sorted(moving) if words == [EVERY] else words:
        table, trial, name = word.partition("=")
        base = table.removesuffix(CURRENT)
        name = name if trial else renamed.get(base, base) + table[len(base):]
        if table not in moving or trial and not TRIAL.fullmatch(name) or name in found:
            raise ValueError(f"{word}: tables is [{EVERY!r}], or tables that move, each once, as <table> or <table>=<a name>_smoke")
        found[name] = table
    return found


def run_config(args):
    """launch-run's run config of a run of its `job` (the copy, unless it names another) for its `tables`; ValueError when
    they name none that moves."""
    words = args.get("tables")
    if not isinstance(words, list) or not words or not all(isinstance(each, str) for each in words):
        raise ValueError(f"tables is what {NAME} moves, a list")
    placed(words, collect_lane.contract())
    return {"ops": {OPS.get(str(args.get("job")), OPS["job"]): {"config": {"tables": words}}}}


def run_tags(platform):
    """Its run's task: its role, under the run path Dagster may pass (infra/aws table-move.tf), and its size."""
    return collect_lane.task_tags(platform, platform[NAME]["size"], NAME, platform[NAME]["role"])


def publisher(command, *arguments, env, **how):
    """The publisher's `command`, under this run's environment and `env`; its log is the step's."""
    program = os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
    return subprocess.run([program, command, *arguments], env=collect_lane.unblank({**os.environ, **env}), check=False, **how)


def answered(session, platform, name):
    """A table's metadata as Glue answers it at the door the lanes ask, signed as they sign."""
    import urllib3
    from botocore.auth import SigV4Auth
    from botocore.awsrequest import AWSRequest

    space, table = name.split(".")
    door = collect_lane.glue_client(platform)[collect_lane.env_name("LAKEHOUSE_CATALOG_URI")]
    ask = AWSRequest(method="GET", url=f"{door}/v1/catalogs/{platform['account']['id']}/namespaces/{space}/tables/{table}")
    SigV4Auth(session.get_credentials().get_frozen_credentials(), "glue", platform["region"]).add_auth(ask)
    answer = urllib3.request("GET", ask.url, headers=dict(ask.headers.items()), timeout=60, retries=urllib3.Retry(
        5, backoff_factor=1, status_forcelist=(429, 500, 502, 503, 504)))
    if answer.status != 200:
        raise RuntimeError(f"Glue answered {answer.status} for {name}")
    return answer.json()["metadata"]


def shape(metadata):
    """{part: value} of a table's metadata, each column, spec, order, snapshot, property and reference a part of its own;
    its clocks, counters and logs are none, nor is a column's comment."""
    parts = {name: metadata.get(name) for name in ("table-uuid", "format-version", "location", "current-schema-id",
                                                   "default-spec-id", "default-sort-order-id", "last-column-id",
                                                   "last-partition-id")}
    # A table without a snapshot says so in three ways.
    parts["current-snapshot-id"] = metadata.get("current-snapshot-id", -1) or -1
    for schema in metadata.get("schemas") or []:
        at = f"schemas.{schema['schema-id']}"
        parts[at] = [each["name"] for each in schema["fields"]]
        parts |= {f"{at}.{each['name']}": {key: each.get(key) for key in ("id", "type", "required")} for each in schema["fields"]}
    # A table in no order, or in one part, may say so or say nothing.
    for name, key in (("partition-specs", "spec-id"), ("sort-orders", "order-id")):
        parts |= {f"{name}.{each[key]}": each["fields"] for each in metadata.get(name) or [] if each["fields"]}
    parts |= {f"snapshots.{each['snapshot-id']}": each for each in metadata.get("snapshots") or []}
    for name in ("properties", "refs"):
        parts |= {f"{name}.{key}": value for key, value in (metadata.get(name) or {}).items()}
    return parts


def otherwise(before, after, written=False):
    """{part: [before, after]} where two metadata of a table differ. With `written`, `after` is a later one, and what
    commits of rows change of it is no difference."""
    one, other = shape(before), shape(after)
    return {part: [one.get(part), other.get(part)] for part in sorted(one.keys() | other.keys())
            if one.get(part) != other.get(part)
            and not (written and (MOVES.fullmatch(part) or part.startswith("snapshots.") and part not in one))}


def hive(kind):
    """A column's type as Glue writes it, of the one in Iceberg's metadata; KeyError for one no table holds."""
    if isinstance(kind, dict):
        return f"array<{hive(kind['element'])}>"
    return kind.replace(" ", "") if kind.startswith("decimal(") else HIVE[kind]


def entry_of(name, location, metadata):
    """What Glue is told of the table `name` whose metadata is the file at `location`: the entry Iceberg's own Glue
    catalogs make, its columns with their numbers in it, for Glue answers a table's columns from here."""
    schema = next(each for each in metadata["schemas"] if each["schema-id"] == metadata["current-schema-id"])
    return {"Name": name.split(".")[1], "TableType": "EXTERNAL_TABLE",
            "Parameters": {"table_type": "ICEBERG", "metadata_location": location},
            "StorageDescriptor": {"Location": metadata["location"], "Columns": [
                {"Name": each["name"], "Type": hive(each["type"]), "Parameters": {
                    "iceberg.field.id": str(each["id"]), "iceberg.field.optional": str(not each["required"]).lower(),
                    "iceberg.field.current": "true"}} for each in schema["fields"]]}}


def entries(session):
    """Glue's own door to its entries. One that refuses for being asked too often is asked again, and more slowly."""
    from botocore.config import Config

    return session.client("glue", config=Config(retries={"mode": "adaptive", "max_attempts": 10}))


def register(glue, name, location, metadata):
    """Sets the entry `name` to the metadata file at `location`: the file it named until now, or None for a new one. It is
    set as it was read or not at all (its version), so a commit in between is refused and not undone."""
    space, table = name.split(".")
    entry = entry_of(name, location, metadata)
    try:
        held = glue.get_table(DatabaseName=space, Name=table)["Table"]
    except glue.exceptions.EntityNotFoundException:
        glue.create_table(DatabaseName=space, TableInput=entry)
        return None
    if held["Parameters"]["metadata_location"] != location:
        glue.update_table(DatabaseName=space, TableInput=entry, VersionId=held["VersionId"], SkipArchive=True)
    return held["Parameters"]["metadata_location"]


def counted(names, platform):
    """{name: its rows, or what is wrong} as DuckDB counts them at Glue: a lane's own way of reading."""
    from foundation_dagster import contract_judge

    with tempfile.TemporaryDirectory(prefix=f"{NAME}-") as work:
        env = {**collect_lane.glue_client(platform), collect_lane.env_name("LAKEHOUSE_QUERY_WORK"): work}

        def run(lines, arguments):
            publisher("lakehouse-query", *arguments, env=env, text=True,
                      input="".join(f"{line}\n" for line in lines)).check_returncode()

        answers = contract_judge.lakehouse([(name, "SELECT count(*) AS rows FROM {source}", None) for name in names], run)
    return {name: answer.get("error") or ("absent" if answer.get("absent") else int(answer["rows"][0]["rows"]))
            for name, answer in zip(names, answers, strict=True)}


def told_only(part, held, seen, metadata):
    """Whether what Glue answers otherwise of `part` is written down and refuses nothing, for no reader of ours takes it from
    the answer: a property it adds, or what it leaves out of a schema that is no longer the table's (an entry holds the
    present columns alone, and Glue answers every schema from it)."""
    kind, _, rest = part.partition(".")
    left_out = seen is None or isinstance(seen, list) and seen == [each for each in held or () if each in seen]
    return (kind == "properties" and held is None
            or kind == "schemas" and left_out and rest.split(".")[0] != str(metadata["current-schema-id"]))


def move(name, copied, session, glue, s3, platform):
    """Registers one copied table at Glue under `name`: (what its log line says, what is wrong with it)."""
    location = copied["metadata_location"]
    metadata = collect_lane.metadata_at(s3, location)
    line, wrong = {**copied, "at_glue": name}, []
    if set(copied["differs"]) - OLD_CATALOGS_OWN:
        return line, [f"its file is not what the old catalog says in {copied['differs']}"]
    line["was"] = register(glue, name, location, metadata)
    # A trial's entry has had its change, which is Spark's to write (spark_maintenance.py reshape).
    if line["was"] not in (None, location) and not TRIAL.fullmatch(name):
        written = collect_lane.metadata_at(s3, line["was"])
        if location in [each["metadata-file"] for each in written.get("metadata-log") or []]:
            line["written_at_glue"] = otherwise(metadata, written, written=True)
            wrong += [f"what Glue wrote of it is otherwise in {part}" for part in line["written_at_glue"]]
    line["answered"] = otherwise(metadata, answered(session, platform, name))
    wrong += [f"Glue answers {part} otherwise" for part, (held, seen) in line["answered"].items()
              if not told_only(part, held, seen, metadata)]
    newest = shape(metadata).get(f"snapshots.{metadata.get('current-snapshot-id')}", {"summary": {}})
    line |= {"snapshot": metadata.get("current-snapshot-id"), "rows": int(newest["summary"].get("total-records", 0)),
             "refs": len(metadata.get("refs") or {})}
    return line, wrong


def told(line):
    """A table's line of the run's log: of what is otherwise, the first twenty parts."""
    return json.dumps({key: dict(list(value.items())[:20]) if isinstance(value, dict) else value for key, value in line.items()},
                      ensure_ascii=False)


def copy(words, platform, log):
    """The move of `words`: what is wrong, one line a table."""
    import boto3

    session = boto3.Session(region_name=platform["region"])
    glue, s3, names = entries(session), session.client("s3"), placed(words, platform)
    at_glue = collect_lane.glue_client(platform)
    # That Glue takes what our writer does, asked of the check's own tables. The tables come all the same, and the run fails
    # at its end.
    writes = publisher("check-lakehouse-catalog-writes", env={
        "LAKEHOUSE_CHECK_CATALOG_URI": at_glue[collect_lane.env_name("LAKEHOUSE_CATALOG_URI")],
        "LAKEHOUSE_CHECK_WAREHOUSE": at_glue[collect_lane.env_name("LAKEHOUSE_WAREHOUSE")],
        "LAKEHOUSE_CHECK_TABLE": WRITES_CHECK})
    refused = [f"the check of our writes ended with code {writes.returncode}"] if writes.returncode else []
    with tempfile.TemporaryDirectory(prefix=f"{NAME}-") as work:
        answers = pathlib.Path(work) / "answers.jsonl"
        done = publisher("copy-lakehouse-tables", "--answers", str(answers), "--region", platform["region"],
                         *sorted(set(names.values())), env={
                             **collect_lane.engine_log_environment(),
                             **collect_lane.run_catalog_client(session.client("ssm"), platform["checks"]["catalog_principal"])})
        copies = answers.read_text(encoding="utf-8").splitlines() if answers.exists() else []
    copied = {each["table"]: each for each in map(json.loads, copies)}
    refused += [f"the copy ended with code {done.returncode}"] if done.returncode else []
    lines = {}
    for name, table in names.items():
        if table not in copied:
            refused.append(f"{table}: not copied")
            continue
        try:
            lines[name], wrong = move(name, copied[table], session, glue, s3, platform)
        except Exception as error:  # the others are still registered, and the run fails at its end
            refused.append(f"{name}: {error!r}"[:500])
            continue
        refused += [f"{name}: {each}" for each in wrong]
    # A new name is no table of this release, which is asked of its own alone.
    known = [name for name, line in lines.items() if "rows" in line and (name == names[name] or TRIAL.fullmatch(name))]
    for name, rows in (counted(known, platform) if known else {}).items():
        lines[name]["counted"] = rows
        if rows != lines[name]["rows"]:
            refused.append(f"{name}: DuckDB reads {rows} rows, its snapshot says {lines[name]['rows']}")
    for line in lines.values():
        log(f"{NAME}: {told(line)}")
    if words == [EVERY]:
        refused += others(glue, names)
    return refused


def others(glue, names):
    """What Glue holds beside `names` once every table is there: a trial's entry is let go (its files are its table's), and
    any other is a table no one asked for."""
    held = [f"{space}.{each['Name']}" for space in ("silver", "gold")
            for page in glue.get_paginator("get_tables").paginate(DatabaseName=space) for each in page["TableList"]]
    for name in filter(TRIAL.fullmatch, held):
        glue.delete_table(DatabaseName=name.split(".")[0], Name=name.split(".")[1])
    return [f"{name}: at Glue, and none of the tables that move" for name in held if name not in names and not TRIAL.fullmatch(name)]


def rehearsed(words, platform):
    """The reconcile at Glue, as the deployment that switches the lanes runs it (infra/aws lakehouse-tables.tf), of those of
    `words` that have their own name there: whether it ended well. Its own log says what it made."""
    lakekeeper = json.loads(collect_lane.LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))
    declaration = {**lakekeeper["reconciler"], "warehouse": lakekeeper["warehouse"], "lanes": {}, "operator": "",
                   "tables": [name for name, table in placed(words, platform).items() if name == table], "drift": "report"}
    return publisher("reconcile-lakehouse-tables", env={
        **collect_lane.glue_client(platform),
        "LAKEHOUSE_RECONCILE_DECLARATION": base64.b64encode(gzip.compress(json.dumps(declaration).encode())).decode()}).returncode == 0


def jobs(platform):
    """Its three jobs."""
    from dagster import job, op

    @op(name=OPS["job"], pool=NAME, config_schema={"tables": [str]})
    def copy_and_register(context):
        refused = copy(context.op_config["tables"], platform, context.log.info)
        if refused:
            raise collect_lane.deterministic_failure(context, "; ".join(refused)[:4000])

    @op(name=OPS["reshape"], pool=NAME, config_schema={"tables": [str]})
    def change(context):
        names, held = sorted(placed(context.op_config["tables"], platform)), maintenance.contract()
        invocation = maintenance.run_spark(context, names, platform, held, {
            **maintenance.plan(names, held), "steps": ["reshape"], "glue": platform["region"]})
        for result in invocation.get_results(implicit_materializations=False):
            context.log.info(f"{NAME}: " + json.dumps({"at_glue": ".".join(result.asset_key.path[1:]), **{
                step: each.value for step, each in result.metadata.items()}}, ensure_ascii=False))
        failed = maintenance.failed_tables(invocation.get_custom_messages())
        if failed:
            raise collect_lane.deterministic_failure(context, f"not reshaped: {', '.join(failed)}")

    @op(name=OPS["reconcile"], pool=NAME, config_schema={"tables": [str]})
    def rehearse(context):
        if not rehearsed(context.op_config["tables"], platform):
            raise collect_lane.deterministic_failure(context, "the reconcile at AWS Glue refused a table: its log says which")

    @job(name=f"{NAME}_job", run_tags=run_tags(platform),
         description="Copies the named tables to AWS Glue's catalog, registers them there and reads them back, by hand.")
    def moved():
        copy_and_register()

    @job(name=f"{NAME}_reshape", run_tags=run_tags(platform),
         description="Writes the named tables' files at AWS Glue's catalog again in the tables' own order, by hand.")
    def reshaped():
        change()

    @job(name=f"{NAME}_reconcile", run_tags=run_tags(platform),
         description="Asks of the named tables at AWS Glue's catalog what a deployment asks of them first, by hand.")
    def reconciled():
        rehearse()

    return [moved, reshaped, reconciled]

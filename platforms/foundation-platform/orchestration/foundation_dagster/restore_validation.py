"""The monthly restore drill's content check: a restored copy is a pass only when its databases answer with their tables.

AWS Backup restore testing restores each instance's latest monthly snapshot and deletes the copy after the validation
window (infra/aws backup.tf). When a restore job of the plan completes, EventBridge starts the restore validation state
machine, which runs this file in its own task (infra/aws restore-validation.tf) with the event's detail as one JSON
argument. It reads the copy's endpoint and the source's master secret, logs in to each database the contract expects on
that instance (RESTORE_EXPECTED_DATABASES), counts its tables and their estimated rows, and puts the verdict on the
restore job (PutRestoreValidationResult): SUCCESSFUL only when every expected database has a table with rows. Anything
that stops the check is a FAILED verdict with the reason, never silence. It prints one JSON line per database and the
verdict. On the platform instance's copy (RESTORE_CANARY) it also runs `foundation-member-api check-canary`, which opens
the canary member's contact with the live keys: a copy whose contacts no longer open is no backup to come back from.

A restore from a snapshot keeps the password the snapshot holds (RDS restores a managed master secret for Oracle
alone), and RDS rotates the source's managed secret, so the secret's previous version is tried after its current one.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from urllib.parse import quote

from foundation_dagster.collect_lane import env_name

# The secret's versions a snapshot's password can be: rotated at most once since the monthly snapshot it restores.
SECRET_STAGES = ("AWSCURRENT", "AWSPREVIOUS")
# The image's member API (orchestration/deploy/Dockerfile.aws); its keys are the task's environment (restore-validation.tf).
CHECK_CANARY = ("/opt/foundation-platform/release/foundation-member-api", "check-canary")
CANARY_OPENED = {"canary": "opened"}
TABLES = """
SELECT count(*), coalesce(sum(greatest(c.reltuples, 0)), 0)::bigint
FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg_toast%'
"""


def instance_id(arn):
    """arn:aws:rds:<region>:<account>:db:<identifier> → <identifier>."""
    return arn.split(":db:", 1)[1]


def secret_logins(secrets, secret_arn):
    """The secret's (username, password) at each stage that exists, current first."""
    for stage in SECRET_STAGES:
        try:
            value = json.loads(secrets.get_secret_value(SecretId=secret_arn, VersionStage=stage)["SecretString"])
        except secrets.exceptions.ResourceNotFoundException:
            continue
        yield value["username"], value["password"]


def count_tables(connect, endpoint, logins, database):
    """(tables, estimated rows) of one database, logging in with the first login it takes."""
    refused = None
    for username, password in logins:
        try:
            connection = connect(host=endpoint["Address"], port=endpoint["Port"], dbname=database, user=username,
                                 password=password, sslmode="require", connect_timeout=30)
        except Exception as error:  # noqa: BLE001 - the next stage's password may be the snapshot's
            refused = error
            continue
        try:
            with connection.cursor() as cursor:
                cursor.execute(TABLES)
                return cursor.fetchone()
        finally:
            connection.close()
    raise RuntimeError(f"no login of the source's secret opens {database}: {type(refused).__name__}")


def open_canary(run, endpoint, logins, database, env):
    """Whether check-canary opens the canary's contact in the copy's `database`, logging in as the first login that works.
    The password goes in PGPASSWORD, never in the URL; the command's own errors go to the task's log."""
    for username, password in logins:
        url = f"postgres://{quote(username, safe='')}@{endpoint['Address']}:{endpoint['Port']}/{database}?sslmode=require"
        done = run(list(CHECK_CANARY), env={**env, env_name("MEMBER_API_DATABASE_URL"): url,
                                            "PGPASSWORD": password},
                   stdout=subprocess.PIPE, text=True, timeout=300, check=False)
        lines = done.stdout.strip().splitlines()
        if done.returncode == 0 and lines and json.loads(lines[-1]) == CANARY_OPENED:
            return True
    return False


def check(detail, expected, rds, secrets, connect, canary=None, run=None, env=None):
    """(status, message, rows) for one completed restore job's copy."""
    source = instance_id(detail["sourceResourceArn"])
    wanted = expected.get(source)
    if not wanted:
        return "FAILED", f"no database is expected on {source} (RESTORE_EXPECTED_DATABASES)", []
    copy = rds.describe_db_instances(DBInstanceIdentifier=instance_id(detail["createdResourceArn"]))["DBInstances"][0]
    master = rds.describe_db_instances(DBInstanceIdentifier=source)["DBInstances"][0]["MasterUserSecret"]["SecretArn"]
    logins = list(secret_logins(secrets, master))
    rows, short = [], []
    for database in wanted:
        tables, estimated = count_tables(connect, copy["Endpoint"], logins, database)
        rows.append({"database": database, "tables": tables, "estimated_rows": estimated})
        if not tables or not estimated:
            short.append(database)
    counts = ", ".join(f"{row['database']} {row['tables']} tables ~{row['estimated_rows']} rows" for row in rows)
    if short:
        return "FAILED", f"{source}: empty {', '.join(short)} ({counts})", rows
    if canary and canary["instance"] == source:
        if not open_canary(run, copy["Endpoint"], logins, canary["database"], env):
            return "FAILED", f"{source}: the canary member's contact does not open ({counts})", rows
        rows.append({"database": canary["database"], "canary": "opened"})
        counts += ", canary opened"
    return "SUCCESSFUL", f"{source}: {counts}", rows


def main(argv, env=os.environ, boto3=None, connect=None, run=subprocess.run):
    if boto3 is None:  # pragma: no cover - the task's own clients
        import boto3
    if connect is None:  # pragma: no cover
        from psycopg2 import connect
    detail = json.loads(argv[1])
    backup = boto3.client("backup")
    try:
        status, message, rows = check(detail, json.loads(env["RESTORE_EXPECTED_DATABASES"]), boto3.client("rds"),
                                      boto3.client("secretsmanager"), connect, json.loads(env.get("RESTORE_CANARY", "null")),
                                      run, dict(env))
    except Exception as error:  # noqa: BLE001 - a check that cannot finish is a failed restore, said on the job
        status, message, rows = "FAILED", f"the check stopped: {type(error).__name__}: {error}", []
    for row in rows:
        print(json.dumps(row))
    backup.put_restore_validation_result(RestoreJobId=detail["restoreJobId"], ValidationStatus=status,
                                         ValidationStatusMessage=message)
    print(json.dumps({"restore_job": detail["restoreJobId"], "status": status, "message": message}))
    return 0 if status == "SUCCESSFUL" else 1


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main(sys.argv))

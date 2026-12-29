"""The monthly restore drill's content check: a restored copy is a pass only when its databases answer with their tables.

AWS Backup restore testing restores each instance's latest monthly snapshot and deletes the copy after the validation
window (infra/aws-base backup.tf). When a restore job of the plan completes, EventBridge starts the restore validation state
machine, which runs this file in its own task (infra/aws restore-validation.tf) with the event's detail as one JSON
argument. It reads the copy's endpoint and the source's master secret, logs in to each database the contract expects on
that instance (RESTORE_EXPECTED_DATABASES), counts its tables and their estimated rows, and puts the verdict on the
restore job (PutRestoreValidationResult): SUCCESSFUL only when every expected database has a table with rows. Anything
that stops the check is a FAILED verdict with the reason, never silence. It prints one JSON line per database and the
verdict. On the platform instance's copy (RESTORE_CANARY) it also runs `foundation-member-api check-canary`, which opens
the canary member's contact with the live keys: a copy whose contacts no longer open is no backup to come back from.
The same for Zitadel's master key (RESTORE_MASTERKEY): the live key must open the copy's sign-in key, and Zitadel itself
must have signed a token on the copy just before (restore_sign_in.py; the state machine adds its end as `signIn`).
The catalog's copy (RESTORE_CATALOG) also says how many tables it lists, to hold against the declared ones.

A restore from a snapshot keeps the password the snapshot holds (RDS restores a managed master secret for Oracle
alone), and RDS rotates the source's managed secret, so the secret's previous version is tried after its current one.
"""

from __future__ import annotations

import base64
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
# Zitadel's newest token signing key, encrypted with one of its own keys, which the master key encrypts (v4.23.2
# internal/crypto aes.go and database/database.go: AES-256-CFB, the IV first).
SIGNING_KEY = """
SELECT k.key, w.private_key->>'Crypted'
FROM projections.web_keys1 w JOIN system.encryption_keys k ON k.id = w.private_key->>'KeyID'
ORDER BY w.creation_date DESC LIMIT 1
"""
# How restore_sign_in.py prove ends when the copy's Zitadel signed a token.
SIGNED_IN = "exit 0"
# The owner of a database, unless the login owns it itself.
OWNER = "SELECT quote_ident(pg_get_userbyid(datdba)) FROM pg_database WHERE datname = '{}' AND pg_get_userbyid(datdba) <> current_user"
# The tables Lakekeeper answers (v0.15.3 migrations/20260813000000: neither dropped nor still being made).
LISTED = "SELECT count(*) FROM tabular WHERE typ = 'table' AND deleted_at IS NULL AND metadata_location IS NOT NULL"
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


def ask(connect, endpoint, logins, database, statement, answers=True):
    """The statement's first row in one database (None of one that answers none), as the first login it takes."""
    refused = None
    for username, password in logins:
        try:
            connection = connect(host=endpoint["Address"], port=endpoint["Port"], dbname=database, user=username,
                                 password=password, sslmode="verify-full", connect_timeout=30)
        except Exception as error:  # noqa: BLE001 - the next stage's password may be the snapshot's
            refused = error
            continue
        try:
            connection.autocommit = True
            with connection.cursor() as cursor:
                cursor.execute(statement)
                return cursor.fetchone() if answers else None
        finally:
            connection.close()
    raise RuntimeError(f"no login of the source's secret opens {database}: {type(refused).__name__}")


def take(connect, endpoint, logins, database):
    """Gives the master the rights of the copy's `database`'s owner. A database that is its role's alone lets no one else
    connect, and the master holds the role without its rights (database-bootstrap.sql). The copy is deleted after."""
    owner = ask(connect, endpoint, logins, "postgres", OWNER.format(database))
    if owner:
        ask(connect, endpoint, logins, "postgres", f"GRANT {owner[0]} TO CURRENT_USER WITH INHERIT TRUE", answers=False)


def decrypt(run, key, sealed):
    """AES-256-CFB by the image's openssl. A failure is told without the command, whose arguments hold the key."""
    done = run(["openssl", "enc", "-d", "-aes-256-cfb", "-K", key.hex(), "-iv", sealed[:16].hex()], input=sealed[16:],
               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=False)
    if done.returncode:
        raise RuntimeError(f"openssl ended with {done.returncode}")
    return done.stdout


def masterkey_opens(run, connect, endpoint, logins, held, master):
    """Whether the master key opens the copy's signing key. CFB refuses no wrong key: it answers noise, and Zitadel
    starts on it. So only what reads as a JSON Web Key counts as opened."""
    take(connect, endpoint, logins, held["database"])
    row = ask(connect, endpoint, logins, held["database"], SIGNING_KEY)
    if not row:
        raise RuntimeError(f"{held['database']} holds no signing key")
    own_key = decrypt(run, master.encode(), base64.urlsafe_b64decode(row[0]))
    try:
        return "kty" in json.loads(decrypt(run, own_key, base64.b64decode(row[1])))
    except (ValueError, TypeError):
        return False


def open_canary(run, endpoint, logins, database, env):
    """Whether check-canary opens the canary's contact in the copy's `database`, logging in as the first login that works.
    The password goes in PGPASSWORD, never in the URL; the command's own errors go to the task's log."""
    for username, password in logins:
        url = f"postgres://{quote(username, safe='')}@{endpoint['Address']}:{endpoint['Port']}/{database}?sslmode=verify-full"
        done = run(list(CHECK_CANARY), env={**env, env_name("MEMBER_API_DATABASE_URL"): url,
                                            "PGPASSWORD": password},
                   stdout=subprocess.PIPE, text=True, timeout=300, check=False)
        lines = done.stdout.strip().splitlines()
        if done.returncode == 0 and lines and json.loads(lines[-1]) == CANARY_OPENED:
            return True
    return False


def check(detail, expected, rds, secrets, connect, canary=None, run=None, env=None, masterkey=None, catalog=None):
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
        take(connect, copy["Endpoint"], logins, database)
        tables, estimated = ask(connect, copy["Endpoint"], logins, database, TABLES)
        rows.append({"database": database, "tables": tables, "estimated_rows": estimated})
        if not tables or not estimated:
            short.append(database)
    counts = ", ".join(f"{row['database']} {row['tables']} tables ~{row['estimated_rows']} rows" for row in rows)
    if short:
        return "FAILED", f"{source}: empty {', '.join(short)} ({counts})", rows
    if catalog and catalog["instance"] == source:
        listed = ask(connect, copy["Endpoint"], logins, catalog["database"], LISTED)[0]
        if not listed:
            return "FAILED", f"{source}: {catalog['database']} lists no table ({counts})", rows
        rows.append({"database": catalog["database"], "listed": listed})
        counts += f", {listed} tables listed"
    if canary and canary["instance"] == source:
        if not open_canary(run, copy["Endpoint"], logins, canary["database"], env):
            return "FAILED", f"{source}: the canary member's contact does not open ({counts})", rows
        rows.append({"database": canary["database"], "canary": "opened"})
        counts += ", canary opened"
    if masterkey and masterkey["instance"] == source:
        master = json.loads(secrets.get_secret_value(SecretId=masterkey["secret"])["SecretString"])["masterkey"]
        if not masterkey_opens(run, connect, copy["Endpoint"], logins, masterkey, master):
            return "FAILED", f"{source}: the master key does not open {masterkey['database']} ({counts})", rows
        rows.append({"database": masterkey["database"], "masterkey": "opens"})
        if detail.get("signIn") != SIGNED_IN:
            return "FAILED", f"{source}: Zitadel did not sign in on the copy: {detail.get('signIn')} ({counts}, master key opens)", rows
        rows.append({"database": masterkey["database"], "sign_in": "token signed"})
        counts += ", master key opens, Zitadel signed a token"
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
                                      run, dict(env), json.loads(env.get("RESTORE_MASTERKEY", "null")),
                                      json.loads(env.get("RESTORE_CATALOG", "null")))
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

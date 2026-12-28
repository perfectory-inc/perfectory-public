"""Databases restored from snapshots for one run of a lane, and gone when the run ends.

A lane whose contract entry has `restored_databases` (config/aws-platform.contract.json collect.lanes) reads copies of
other databases that it may not reach: the old Gongzzang's member tables (`source`) and its login server's (`logins`),
from the snapshots its account shared with this one. `lease` restores each as an instance of this account straight from
the shared snapshot (never a copy of it), all at once, in the platform database's subnets and security group, so the
run's task reaches it as it reaches the platform database; gives it a password no one else holds; hands the run its
address; and deletes it when the run ends, whether
the run succeeded, failed or was stopped (no final snapshot, no automated backups kept). An instance that outlives its
run anyway (the run's task was killed between the restore and the delete) carries its expiry as a tag, and `sweep`
deletes every restored instance whose expiry has passed: each lease sweeps first, and the code location's sensor
`restored_database_sweep` sweeps every hour whether a lane runs or not. Nothing is left in this account afterwards.

The password and the address are the run's alone: the address is in the command's environment, never in a log line.
"""

import contextlib
import datetime
import json
import secrets
import time
import urllib.parse

# Tags every restored instance carries: the lane it was restored for, and when it is to be gone.
FOR_TAG = "perfectory-platform:restored-for"
EXPIRES_TAG = "perfectory-platform:expires-at"
# The instance identifier's beginning; the lanes' IAM may restore, change and delete only instances named so.
PREFIX = "perfectory-platform-restored-"
# The longest a restored instance may take to come up, and to take its new password (RDS restores a 1 TB snapshot's
# volume lazily, so the instance is up before its blocks are read).
AVAILABLE_SECONDS = 3600
POLL_SECONDS = 30


def spec(lane):
    """The lane's `restored_databases` ({name: entry}), or none."""
    return lane.get("restored_databases", {})


def identifier(name, run_id):
    """The instance's name: the run's and the copy's (its FOR_TAG names the lane), of letters, digits and hyphens."""
    return f"{PREFIX}{run_id[:8]}-{name}"


def expires_at(now, hours):
    """The expiry tag's value: `hours` after `now`, in UTC, to the second."""
    return (now + datetime.timedelta(hours=hours)).strftime("%Y-%m-%dT%H:%M:%SZ")


def expired(tags, now):
    """Whether an instance with these tags ({key: value}) is a restored one whose expiry has passed."""
    when = tags.get(EXPIRES_TAG)
    if FOR_TAG not in tags or when is None:
        return False
    return datetime.datetime.strptime(when, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=datetime.timezone.utc) <= now


def delete(rds, name, log):
    """Deletes instance `name`, keeping nothing of it; True once RDS took the request or the instance is gone."""
    try:
        rds.delete_db_instance(DBInstanceIdentifier=name, SkipFinalSnapshot=True, DeleteAutomatedBackups=True)
    except rds.exceptions.DBInstanceNotFoundFault:
        return True
    except rds.exceptions.InvalidDBInstanceStateFault as refused:
        # Already being deleted, or in a state RDS deletes only later: the sweep tries again.
        log(f"restored database {name}: not deleted yet ({refused.response['Error']['Code']})")
        return False
    log(f"restored database {name}: deleted")
    return True


def sweep(rds, log, now=None):
    """Deletes every restored instance whose expiry has passed; the names it asked RDS to delete."""
    now = now or datetime.datetime.now(datetime.timezone.utc)
    swept = []
    for page in rds.get_paginator("describe_db_instances").paginate():
        for instance in page["DBInstances"]:
            name = instance["DBInstanceIdentifier"]
            tags = {tag["Key"]: tag["Value"] for tag in instance.get("TagList", [])}
            if name.startswith(PREFIX) and expired(tags, now) and instance["DBInstanceStatus"] != "deleting":
                if delete(rds, name, log):
                    swept.append(name)
    return swept


def wait(rds, name, settled, sleep=time.sleep, clock=time.monotonic):
    """Polls instance `name` until `settled(instance)`; the instance. TimeoutError after AVAILABLE_SECONDS."""
    deadline = clock() + AVAILABLE_SECONDS
    while True:
        instance = rds.describe_db_instances(DBInstanceIdentifier=name)["DBInstances"][0]
        if settled(instance):
            return instance
        if clock() > deadline:
            raise TimeoutError(f"restored database {name} is {instance['DBInstanceStatus']} after {AVAILABLE_SECONDS} s")
        sleep(POLL_SECONDS)


def available(instance):
    return instance["DBInstanceStatus"] == "available" and not instance.get("PendingModifiedValues")


def restore(rds, platform, home, name, wanted, job_id, log, now):
    """Asks RDS for instance `name` of the snapshot `wanted` names, in the platform database's (`home`) network."""
    try:
        rds.restore_db_instance_from_db_snapshot(
            DBInstanceIdentifier=name,
            DBSnapshotIdentifier=wanted["snapshot"],
            DBInstanceClass=wanted["instance_class"],
            DBSubnetGroupName=home["DBSubnetGroup"]["DBSubnetGroupName"],
            VpcSecurityGroupIds=[group["VpcSecurityGroupId"] for group in home["VpcSecurityGroups"]],
            # The snapshot is another account's, under its key: the instance is encrypted with this account's own.
            KmsKeyId="alias/aws/rds",
            # No automated backups: the copy lives one run, and a 1 TB copy's first backup held it in backing-up past
            # AVAILABLE_SECONDS (run bb4992a5, 2026-12-18).
            BackupRetentionPeriod=0,
            PubliclyAccessible=False,
            MultiAZ=False,
            DeletionProtection=False,
            AutoMinorVersionUpgrade=False,
            CopyTagsToSnapshot=False,
            Tags=[{"Key": FOR_TAG, "Value": job_id},
                  {"Key": EXPIRES_TAG, "Value": expires_at(now, wanted["max_hours"])},
                  *({"Key": key, "Value": value} for key, value in platform["tags"].items())],
        )
        log(f"restored database {name}: restoring {wanted['snapshot']} as {wanted['instance_class']}")
    except rds.exceptions.DBInstanceAlreadyExistsFault:
        # A retry of this run's step: the name is the run's, so the copy is the one its earlier attempt restored.
        log(f"restored database {name}: restored by this run's earlier attempt; waiting for it")


def address(rds, name, log, sleep, clock):
    """Instance `name`'s address (a postgres URL) once it is up, with a new password only this run holds."""
    wait(rds, name, available, sleep, clock)
    password = secrets.token_urlsafe(32)
    rds.modify_db_instance(DBInstanceIdentifier=name, MasterUserPassword=password, ApplyImmediately=True)
    # The new password is pending until RDS applied it.
    sleep(POLL_SECONDS)
    instance = wait(rds, name, available, sleep, clock)
    log(f"restored database {name}: available")
    return (f"postgres://{urllib.parse.quote(instance['MasterUsername'], safe='')}:"
            f"{urllib.parse.quote(password, safe='')}@{instance['Endpoint']['Address']}:"
            f"{instance['Endpoint']['Port']}/{urllib.parse.quote(instance.get('DBName') or 'postgres', safe='')}"
            "?sslmode=verify-full")


@contextlib.contextmanager
def lease(rds, platform, job_id, run_id, lane, log, now=None, sleep=time.sleep, clock=time.monotonic):
    """The address of each of the lane's snapshots restored for this run ({name: address}), all deleted when the block
    ends; none for a lane without `restored_databases`."""
    names = {name: identifier(name, run_id) for name in spec(lane)}
    if not names:
        yield {}
        return
    now = now or datetime.datetime.now(datetime.timezone.utc)
    sweep(rds, log, now)
    # The platform database's network: its subnet group and security group, which the run tasks reach (dagster.tf).
    home = rds.describe_db_instances(DBInstanceIdentifier=platform["database"]["identifier"])["DBInstances"][0]
    asked = []
    try:
        for name, wanted in spec(lane).items():
            asked.append(names[name])
            restore(rds, platform, home, names[name], wanted, job_id, log, now)
        yield {name: address(rds, instance, log, sleep, clock) for name, instance in names.items()}
    finally:
        for instance in asked:
            delete(rds, instance, log)


def within(address, database):
    """`address` naming `database` in place of its own."""
    parts = urllib.parse.urlsplit(address)
    return urllib.parse.urlunsplit(parts._replace(path="/" + urllib.parse.quote(database, safe="")))


def hands_off(platform, lane):
    """Whether the lane hands its copies on: it names a `handoff` that is not `held`, and the task it names is active
    (the import's one switch, contract member_import.active, which turns its token and key permissions off too)."""
    return "handoff" in lane and "held" not in lane["handoff"] and platform[lane["handoff"]["to"]].get("active", True)


def environment(platform, lane, copies):
    """What the lane's command is told of its `copies` ({name: address}): each one's address, and whether the run hands
    them on after it, so that what is to be there first is written (gongzzang_member_import.rs) and only then."""
    env = {f"{lane['env_prefix']}_{name.upper()}_DATABASE_URL": address for name, address in copies.items()}
    if hands_off(platform, lane):
        env[f"{lane['env_prefix']}_HANDS_ON"] = "1"
    return env


def hand_off(platform, lane, copies, log, secrets_client, sfn, sleep=time.sleep):
    """Hands the restored `copies` ({name: address}) to the task the lane's `handoff` names (its contract entry: the
    member import, infra/aws member-import.tf): writes each one's address, at the database `databases` names in it, to
    that task's source secret as one JSON object, starts its state machine with no input and follows it, and empties the
    secret however it ends. Fails unless it succeeded."""
    handoff = lane["handoff"]
    task = platform[handoff["to"]]
    launcher = f"arn:aws:states:{platform['region']}:{platform['account']['id']}:stateMachine:{task['launcher']}"
    secrets_client.put_secret_value(SecretId=task["source_secret"], SecretString=json.dumps(
        {name: within(copies[name], database) for name, database in handoff["databases"].items()}))
    try:
        execution = sfn.start_execution(stateMachineArn=launcher, input="{}")["executionArn"]
        log(f"{task['launcher']}: started")
        while (status := sfn.describe_execution(executionArn=execution))["status"] == "RUNNING":
            sleep(POLL_SECONDS)
        if status["status"] != "SUCCEEDED":
            raise RuntimeError(f"{task['launcher']} ended {status['status']}: {status.get('error', '')}")
        log(f"{task['launcher']}: succeeded")
    finally:
        # The copies are deleted when the run ends; their addresses go from the secret before that.
        secrets_client.put_secret_value(SecretId=task["source_secret"], SecretString="{}")


def sweep_sensor(platform):
    """Deletes, every hour, each restored database whose expiry passed (sweep): one a run could not delete because its
    task was killed. It requests no run; the code servers' role may describe the instances and delete only the
    restored ones (infra/aws/code-servers.tf)."""
    import boto3
    from dagster import DefaultSensorStatus, SkipReason, sensor

    @sensor(name="restored_database_sweep", default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=3600,
            description="Deletes each database restored for a lane's run whose expiry passed.")
    def swept(context):
        names = sweep(boto3.client("rds", region_name=platform["region"]), context.log.info)
        yield SkipReason(f"swept {', '.join(names)}" if names else "no restored database past its expiry")
    return swept

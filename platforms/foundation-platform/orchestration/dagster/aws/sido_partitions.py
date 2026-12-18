"""The 시도 partitions of the tables a lane commits a 시도 at a time (root ADR-0663 R4, coordinator 2026-12-18).

A Gold versions build whose job commits as it goes (collect_lane.AS_IT_GOES, root ADR-0615) writes each 시도 of its
tables in a commit of its own, and records what each 시도 was built from (foundation_publisher_core partition_states).
Its tables are partitioned by 시도 (the contract's collect.sido_partitions, one list), and a run is one 시도: Dagster
gives a run one data version for every partition it covers (dagster 1.13.27 execute_step: a single-run backfill tags
each partition with the output's version), so only a run a partition gives each 시도 its own version, and a 시도 whose
build changed nothing starts nothing downstream. The lane's pool holds one run at a time (collect_lane.pool), so a
national run is its 시도 one after another; each run starts its own ECS task (about a minute of start-up a 시도).

The run's partition reaches the build as `<env_prefix>_PARTITIONS` (kind_versions_build PARTITIONS_ENV). What a
partition last settled and the version it stands at are read of that partition alone (latest). The build reports
every 시도 of its inputs and head (`sidos` in its summary); one that is no partition would never be asked for, so the
blocking check CHECK fails the run that found it.
"""

from dagster import (AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, AssetRecordsFilter,
                     StaticPartitionsDefinition)
from dagster._core.storage.tags import PARTITION_NAME_TAG

import collect_lane

# The command whose builds commit a 시도 at a time, and the blocking check that each 시도 a build found is a partition.
VERSIONS_COMMAND = "run-gold-versions"
CHECK = "sidos_partitioned"


def codes(platform):
    """The 시도 codes the partitioned tables are cut into (contract collect.sido_partitions)."""
    return platform["collect"]["sido_partitions"]["codes"]


def definition(platform):
    """The partitions of every partitioned table."""
    return StaticPartitionsDefinition(codes(platform))


def partitioned(job_id, lane, job_list=None):
    """Whether lane `job_id`'s tables are partitioned by 시도: a versions build whose job commits as it goes."""
    return lane["command"] == VERSIONS_COMMAND and collect_lane.job(job_id, job_list).get("commits") == collect_lane.AS_IT_GOES


def run_partition(context):
    """The run's 시도, None for a run of a lane that is not partitioned."""
    return context.partition_key if context.has_partition_key else None


def of_run(run):
    """The 시도 partition run `run` built, None for a run of none (or no run).
    shortcut: a lane's checks are not partitioned, so a release asks again only the 시도 of the latest run that stopped
    on a spent budget; partitioned checks (AssetCheckSpec partitions_def) when a second 시도 stops in one release."""
    return run.tags.get(PARTITION_NAME_TAG) if run is not None else None


def environment(lane, partition):
    """What the run's partition gives the build: the 시도 it builds (`<env_prefix>_PARTITIONS`)."""
    return {f"{lane['env_prefix']}_PARTITIONS": partition} if partition is not None else {}


def materializations(instance, key, partition, limit, cursor=None):
    """A page of asset `key`'s materializations, newest first: of its partition `partition` alone when it has one."""
    records = key if partition is None else AssetRecordsFilter(asset_key=key, asset_partitions=[partition])
    return instance.fetch_materializations(records, limit=limit, cursor=cursor)


def latest(instance, key, partition):
    """The newest materialization event of asset `key` (of its partition `partition` when it has one), None without."""
    page = materializations(instance, key, partition, 1)
    return page.records[0].event_log_entry if page.records else None


def specs(key, partitions):
    """The lane's check that each 시도 its build found is a partition; none for a lane that is not partitioned."""
    return [AssetCheckSpec(CHECK, asset=key, blocking=True, description=(
        "Each 시도 the build found in its inputs and head is one of the table's partitions (contract "
        "collect.sido_partitions): one that is not would never be built."))] if partitions else []


def results(key, summary, partitions):
    """The check's verdict on the build's `sidos`; none of a lane that is not partitioned (`partitions` None) or from a
    run that reported none (it built nothing)."""
    found = (summary or {}).get("sidos")
    if partitions is None or found is None:
        return []
    outside = sorted(set(found) - set(partitions.get_partition_keys()))
    return [AssetCheckResult(check_name=CHECK, asset_key=key, passed=not outside, severity=AssetCheckSeverity.ERROR,
                             metadata={"not partitions": ", ".join(outside) or "none"})]

"""The 시도 partitions of the tables a lane commits a 시도 at a time.

A Gold versions build whose job commits as it goes (collect_lane.cut_into_sido) writes each 시도 of its
tables in a commit of its own, and records what each 시도 was built from (foundation_publisher_core partition_states).
Its tables are partitioned by 시도 (the contract's collect.sido_partitions, one list), so a 시도 that moved is built
alone.

A run builds the 시도 Dagster names on it, one partition or a range of them (collect_lane.PARTITION_RANGE_TAGS): the
build reads the nation once and commits each. Whoever asks for every 시도 asks for one run (collect_lane.in_one_run). A
lane's own sensor starts a run a 시도: Dagster gives a run one data version for every partition it covers (dagster
1.13.27 execute_step) and records its checks for none of them (AssetCheckResult.to_asset_check_evaluation), so a 시도
whose build changed nothing would start what reads it, and the conditions that read a 시도's checks (lanes.py
start_condition) would find none. The lane's pool holds one run at a time (collect_lane.pool).

The run's 시도 reach the build as `<env_prefix>_PARTITIONS` (kind_versions_build PARTITIONS_ENV). What a partition last
settled and the version it stands at are read of that partition alone (latest). The build reports every 시도 of its
inputs and head (`sidos` in its summary); one that is no partition would never be asked for, so the blocking check CHECK
fails the run that found it. A 시도 whose rows the build refused fails the run too (refuse_held).

A lane built whole (no partition) that a person narrows to one 시도 takes it as its run's config (RunScope), Dagster's own
input of a run, not a tag of it.
"""

from dagster import (AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, AssetRecordsFilter, Config,
                     StaticPartitionsDefinition)
from pydantic import Field

from foundation_dagster import collect_lane

# The blocking check that each 시도 a build found is a partition.
CHECK = "sidos_partitioned"
# The materialization metadata of a run of one 시도 of a lane built whole: it settles nothing of the whole table
# (alerts.settled). The text is the run tag's it replaces, so what such runs materialized before stays told apart.
ONE_SIDO = "perfectory-platform/sido"


class RunScope(Config):
    """A lane's run config (`ops.<lane id>.config`): `sido`, the one 시도 (two digits) a person's run of a lane built
    whole narrows to, which its command reads as `<env_prefix>_SIDO` (the pairing's lineage stewardship, the place
    link, the search index). Empty, as an automated run's, for every 시도. Owner 2026-12-17: until January a person's
    AWS run covers one 시도 (prod_check launch-run)."""

    sido: str = Field(default="", pattern=r"^([0-9]{2})?$")


def codes(platform):
    """The 시도 codes the partitioned tables are cut into (contract collect.sido_partitions)."""
    return platform["collect"]["sido_partitions"]["codes"]


def definition(platform):
    """The partitions of every partitioned table."""
    return StaticPartitionsDefinition(codes(platform))


def run_partitions(context):
    """The 시도 the run builds, [] for a run of a lane that is not partitioned."""
    return list(context.partition_keys) if context.has_partition_key or context.has_partition_key_range else []


def environment(lane, partitions, sido=""):
    """What the run's 시도 give its command: its partitions (`<env_prefix>_PARTITIONS`, the build's), or the one its
    config narrows a lane built whole to (`<env_prefix>_SIDO`, RunScope)."""
    return {**({f"{lane['env_prefix']}_PARTITIONS": ",".join(partitions)} if partitions else {}),
            **({f"{lane['env_prefix']}_SIDO": sido} if sido else {})}


def refuse_held(job_id, report, partitions):
    """Fails a run whose build refused the rows of one of its 시도 (kind_versions_build `hold`) and went on with the
    others: a run that ends well stands in Dagster for each of its partitions built. A rule's stop: the same rows are
    refused again."""
    held = (report.summary or {}).get("held") if partitions else None
    if held:
        raise collect_lane.RunFailed(f"{job_id}: " + "; ".join(each["why"] for each in held),
                                     report._replace(outcome=collect_lane.STOPPED))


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

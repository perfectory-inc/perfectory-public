"""The 시도 partitions of the tables a lane commits a 시도 at a time.

A Gold versions build whose job commits as it goes (collect_lane.cut_into_sido) writes each 시도 of its
tables in a commit of its own, and records what each 시도 was built from (foundation_publisher_core partition_states).
Its tables are partitioned by 시도 (the contract's collect.sido_partitions, one list), so a 시도 that moved is built
alone. So are the sections of the land document (collect_lane.sections), whose files' list records the same.

A run builds the 시도 Dagster names on it, one partition or a range of them (collect_lane.PARTITION_RANGE_TAGS): the
build reads the nation once and commits each. Whoever asks for every 시도 asks for one run (collect_lane.in_one_run), a
lane's own sensor too, once a day at most (contract collect.sido_partitions.starts), and what the run says is recorded
for each of them (lanes.py of_each_sido). The lane's pool holds one run at a time (collect_lane.pool).

The run's 시도 reach the build as `<env_prefix>_PARTITIONS` (kind_versions_build PARTITIONS_ENV). What a partition last
settled and the version it stands at are read of that partition alone (latest). The build reports every 시도 of its
inputs and head (`sidos` in its summary); one that is no partition would never be asked for, so the blocking check CHECK
fails the run that found it. A 시도 whose rows the build refused is not built, it alone, and fails the run too once the
others are published (refused, findings.LOAD_CLEAN).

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
    AWS run covers one 시도 (prod_check launch-run). `request`: what a person's run of the closing lane closes or opens
    (public_closing.py), which its command reads as `<env_prefix>_REQUEST`."""

    sido: str = Field(default="", pattern=r"^([0-9]{2})?$")
    request: str = ""


def codes(platform):
    """The 시도 codes the partitioned tables are cut into (contract collect.sido_partitions)."""
    return platform["collect"]["sido_partitions"]["codes"]


def definition(platform):
    """The partitions of every partitioned table."""
    return StaticPartitionsDefinition(codes(platform))


def run_partitions(context):
    """The 시도 the run builds, [] for a run of a lane that is not partitioned."""
    return list(context.partition_keys) if context.has_partition_key or context.has_partition_key_range else []


def environment(lane, partitions, sido="", request=""):
    """What the run's 시도 give its command: its partitions (`<env_prefix>_PARTITIONS`, the build's), or the one its
    config narrows a lane built whole to (`<env_prefix>_SIDO`, RunScope), and its request (`<env_prefix>_REQUEST`)."""
    return {**({f"{lane['env_prefix']}_PARTITIONS": ",".join(partitions)} if partitions else {}),
            **({f"{lane['env_prefix']}_SIDO": sido} if sido else {}),
            **({f"{lane['env_prefix']}_REQUEST": request} if request else {})}


def refused(job_id, report, partitions, assets):
    """The (asset, 시도) of the run whose rows its command refused, going on with the others: every table's of a 시도 a build
    held (kind_versions_build `hold`), or a document's section in one (land_sections_sync). `assets`: {asset: the section it
    is, None of a table}. A run of refused ones alone has nothing its contract step would publish and name them after: it
    ends here, by a rule, for the same rows are refused again."""
    said = {(each.get("section"), each["sido"]): each["why"] for each in (report.summary or {}).get("held") or []}
    held = {(asset, sido): said[section, sido] for asset, section in assets.items() for sido in partitions
            if (section, sido) in said}
    if held and len(held) == len(assets) * len(partitions):
        raise collect_lane.RunFailed(f"{job_id}: " + "; ".join(dict.fromkeys(held.values())),
                                     report._replace(outcome=collect_lane.STOPPED))
    return set(held)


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

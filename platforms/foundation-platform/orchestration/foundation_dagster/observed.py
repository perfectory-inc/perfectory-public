"""Observed sources (W135, coordinator 2026-12-09): a store outside the catalog that a load reads, watched by a sensor
tick in the code server, never by a run on a clock.

Each entry of the contract's `collect.observed_sources` is an asset `observed/<name>` (an observable source asset, so the
UI can observe it too) and one sensor. The sensor reads the store's head and records an observation whose data version
is that head, only when it moved; a lane that names the source in `observes` depends on the asset and starts on that
change (lanes.py INPUTS_CHANGED, as for a producer's table). A tick is the code server's: it costs nothing while
the store does not move. An automation condition on the asset would start a run (an ECS task) at every check, moved or
not; a sensor that reports the event is Dagster's documented way for an external asset.

An entry names `database_head`, a function of the platform's database that gives the store's head, which the code
server's database role executes (the operator requests role, operator_requests.connect): the listing store's is its
versions' count and newest time.
"""

import re

from dagster import (AssetKey, AssetObservation, DataVersion, DefaultSensorStatus, Definitions, SensorResult, SkipReason,
                     observable_source_asset, sensor)

from foundation_dagster import operator_requests
from foundation_dagster.dagster_internals import DATA_VERSION_TAG

def key(name):
    """The asset of observed source `name`."""
    return AssetKey(["observed", name])


def observed_by(lanes):
    """The observed sources the lanes `lanes` name, sorted."""
    return sorted({name for lane in lanes.values() for name in lane.get("observes", [])})


# A database head is a function named schema.name: the contract's name is never more than that in the query.
FUNCTION = re.compile(r"[a-z_]+\.[a-z_]+")


def database_head(name, connect=None):
    """The head function `name`'s answer as a data version, read as the code server's database role."""
    if not FUNCTION.fullmatch(name):
        raise ValueError(f"database_head {name!r} is not a function's schema.name")
    connection = (connect or operator_requests.connect)()
    try:
        with connection.cursor() as cursor:
            cursor.execute(f"SELECT {name}()")
            (value,) = cursor.fetchone()
    finally:
        connection.close()
    return DataVersion(str(value))


def definitions(names, platform):
    """The asset and the sensor of each observed source in `names`."""
    assets, sensors = [], []
    for name in names:
        entry = platform["collect"]["observed_sources"][name]

        @observable_source_asset(key=key(name), group_name="observed", description=entry["$comment"])
        def source(entry=entry):
            return database_head(entry["database_head"])

        @sensor(name=f"{name}_observer", default_status=DefaultSensorStatus.RUNNING,
                minimum_interval_seconds=entry["interval_seconds"], description=entry["$comment"])
        def observer(context, name=name, entry=entry):
            version = database_head(entry["database_head"]).value
            if version == context.cursor:
                return SkipReason(f"{name} is at {version}")
            return SensorResult(asset_events=[AssetObservation(asset_key=key(name), tags={DATA_VERSION_TAG: version})],
                                cursor=version)

        assets.append(source)
        sensors.append(observer)
    return Definitions(assets=assets, sensors=sensors)

"""Observed sources (W135, coordinator 2026-12-09): a store outside the catalog that a load reads, watched by a sensor
tick in the code server, never by a run on a clock.

Each entry of the contract's `collect.observed_sources` is an asset `observed/<name>` (an observable source asset, so the
UI can observe it too) and one sensor. The sensor reads the store's head and records an observation whose data version
is that head, only when it moved; a lane that names the source in `observes` depends on the asset and starts on that
change (lanes.py INPUTS_CHANGED, as for a producer's table). A tick is the code server's: it costs nothing while
the store does not move. An automation condition on the asset would start a run (an ECS task) at every check, moved or
not; a sensor that reports the event is Dagster's documented way for an external asset.

The map-edit gateway's head is `GET <path>/<unit>` of each unit, with the observation token in the entry's
`token_secret` slot: its newest change_seq, no edit (services/foundation-map-edit-gateway). A store in the platform's
database names `database_head`, a function that gives its head, which the code server's database role executes (the
operator requests role, operator_requests.connect): the listing store's is its version events' count and newest time.
"""

import json
import re
import urllib.request

from dagster import (AssetKey, AssetObservation, DataVersion, DefaultSensorStatus, Definitions, SensorResult, SkipReason,
                     observable_source_asset, sensor)
from dagster._core.definitions.data_version import DATA_VERSION_TAG

from foundation_dagster import collect_lane, operator_requests

# The gateway's answer, at most (a head is one small object).
READ_TIMEOUT_SECONDS = 20
# A name of our own: the edge in front of the gateway bans urllib's default (`Python-urllib/3.x`, Cloudflare error 1010,
# a 403 the Worker never sees), and the observer's every tick failed so.
USER_AGENT = "perfectory-platform-observer"


def key(name):
    """The asset of observed source `name`."""
    return AssetKey(["observed", name])


def observed_by(lanes):
    """The observed sources the lanes `lanes` name, sorted."""
    return sorted({name for lane in lanes.values() for name in lane.get("observes", [])})


def token(platform, entry, secrets):
    """The observation token from its source slot (the code server's role reads that slot alone)."""
    slot = platform["collect"]["source_secrets"][entry["token_secret"]]
    return secrets.get_secret_value(SecretId=f"{platform['tags']['project']}/source/{slot}")["SecretString"]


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


def head(platform, entry, secrets, fetch=None, connect=None):
    """The store's head as a data version: its database head function's answer, or each editable unit's newest
    change_seq of the gateway (a unit that takes no edit has none), `unit:seq` joined by commas in unit order."""
    if "database_head" in entry:
        return database_head(entry["database_head"], connect)
    gateway = json.loads(collect_lane.R2_CONNECTIONS.read_text(encoding="utf-8"))[entry["gateway"]]
    bearer = token(platform, entry, secrets)
    fetch = fetch or read

    def seq(unit):
        answer = fetch(f"https://{gateway['public_hostname']}{gateway['request_path']['prefix']}{entry['path']}/{unit}", bearer)
        if answer.get("unit") != unit or not isinstance(answer.get("change_seq"), int):
            raise ValueError(f"{entry['gateway']}: the head of {unit} is not a change_seq: {sorted(answer)}")
        return answer["change_seq"]

    units = sorted(unit for unit, spec in gateway["units"].items() if spec.get("editable"))
    return DataVersion(",".join(f"{unit}:{seq(unit)}" for unit in units))


def read(url, bearer):
    """GET `url` with the bearer token; the JSON answer."""
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {bearer}", "Accept": "application/json",
                                                   "User-Agent": USER_AGENT})
    with urllib.request.urlopen(request, timeout=READ_TIMEOUT_SECONDS) as response:  # noqa: S310 (the contract's https)
        return json.loads(response.read())


def definitions(names, platform, secrets_factory=None):
    """The asset and the sensor of each observed source in `names`."""
    assets, sensors = [], []

    def client():
        if secrets_factory is not None:
            return secrets_factory()
        import boto3

        return boto3.client("secretsmanager", region_name=platform["region"])

    for name in names:
        entry = platform["collect"]["observed_sources"][name]

        @observable_source_asset(key=key(name), group_name="observed", description=entry["$comment"])
        def source(entry=entry):
            return head(platform, entry, client())

        @sensor(name=f"{name}_observer", default_status=DefaultSensorStatus.RUNNING,
                minimum_interval_seconds=entry["interval_seconds"], description=entry["$comment"])
        def observer(context, name=name, entry=entry):
            version = head(platform, entry, client()).value
            if version == context.cursor:
                return SkipReason(f"{name} is at {version}")
            return SensorResult(asset_events=[AssetObservation(asset_key=key(name), tags={DATA_VERSION_TAG: version})],
                                cursor=version)

        assets.append(source)
        sensors.append(observer)
    return Definitions(assets=assets, sensors=sensors)

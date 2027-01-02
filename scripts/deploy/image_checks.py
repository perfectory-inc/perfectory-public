"""What each image must do before it is pushed: it runs, with no network, as its task will start it."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import time

import inputs

sys.path.insert(0, str(inputs.ROOT / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

CONTRACT = json.loads((inputs.ROOT / "platforms/foundation-platform/config/aws-platform.contract.json").read_text(encoding="utf-8"))
# With no network a container's own name has no address, and the JVM asks for it at start: localhost is in every
# container's /etc/hosts.
OFFLINE = ("docker", "run", "--rm", "--network", "none", "--hostname", "localhost")
# A service that starts instead of refusing must not hold the job until its timeout.
START_TIMEOUT_SECONDS = 120
# How long the agent's container may take to say it listens; raon_batch.py waits as long.
AGENT_BOOT_SECONDS = 60


def runs(image: str, entrypoint: str, *arguments: str, options: tuple[str, ...] = ()) -> None:
    subprocess.run([*OFFLINE, *options, "--entrypoint", entrypoint, image, *arguments], check=True)


def refuses(image: str, entrypoint: str, setting: str) -> None:
    """With no setting the program stops, by the name of the setting it lacks: it runs on this machine's processor."""
    ended = subprocess.run([*OFFLINE, "--entrypoint", entrypoint, image], capture_output=True, text=True, check=False, timeout=START_TIMEOUT_SECONDS)
    said = ended.stderr + ended.stdout
    if ended.returncode == 0 or setting not in said:
        raise SystemExit(f"FAIL images: {image} {entrypoint} ended {ended.returncode} without naming {setting}: {redact(said).strip()[-400:]}")


# The names infra/aws/dagster.tf gives the service, with stand-in values: the check reads the instance's own file and
# builds its run launcher, which reaches no network.
INSTANCE_ENVIRONMENT = {
    "AWS_DEFAULT_REGION": "ap-northeast-2",
    "DAGSTER_PG_HOST": "database.invalid", "DAGSTER_PG_PORT": "5432", "DAGSTER_PG_DB": "dagster",
    "DAGSTER_PG_USERNAME": "dagster", "DAGSTER_PG_PASSWORD": "stand-in",
    "DAGSTER_PG_PASSWORD_SECRET": "arn:aws:secretsmanager:ap-northeast-2:000000000000:secret:stand-in:password::",
    "DAGSTER_RUN_TASK_ROLE_ARN": "arn:aws:iam::000000000000:role/stand-in/run/default",
    "DAGSTER_RUN_EXECUTION_ROLE_ARN": "arn:aws:iam::000000000000:role/stand-in/run/execution",
    "DAGSTER_LOG_GROUP": "/stand-in/dagster",
}
INSTANCE_CHECK = """
import importlib
import os
import yaml
from dagster._core.instance.config import dagster_instance_config
from dagster._core.launcher import RunLauncher
from dagster._core.storage.base_storage import DagsterStorage
from dagster._serdes.config_class import ConfigurableClassData
config, _ = dagster_instance_config(os.environ["DAGSTER_HOME"])
launcher = config["run_launcher"]
built = ConfigurableClassData(launcher["module"], launcher["class"], yaml.dump(launcher.get("config") or {})).rehydrate(as_type=RunLauncher)
assert built.secrets_tags == [], "the launcher would list the account's secrets"
assert built.task_role_arn == os.environ["DAGSTER_RUN_TASK_ROLE_ARN"], "a run would carry the service's role"
# Found and no more: made, it asks its database.
storage = config["storage"]["custom"]
assert issubclass(getattr(importlib.import_module(storage["module"]), storage["class"]), DagsterStorage), storage
print("images: the instance loads, its storage is here and its run launcher builds:", type(built).__name__)
"""


def instance_loads(image: str) -> None:
    environment = INSTANCE_ENVIRONMENT | {"DAGSTER_RUN_TASK_DEFINITION_PREFIX": CONTRACT["dagster"]["run_task_definition_prefix"]}
    runs(image, "python", "-c", INSTANCE_CHECK, options=tuple(f"--env={name}={value}" for name, value in environment.items()))


def code_location(image: str) -> None:
    runs(image, "foundation-outbox-publisher", "verify-lakehouse-engine-extensions")
    # The index lane's search engine, by the image's own user on a root it cannot write, as its task runs.
    runs(image, "foundation-outbox-publisher", "verify-search-engine", options=(
        "--read-only", "--tmpfs", "/tmp", f"--env=FOUNDATION_PLATFORM_SEARCH_INDEX_ENGINE_IMAGE={CONTRACT['data_api']['engine_image']}"))
    runs(image, "python", "-c", "import dagster, dagster_aws, dagster_postgres; print('images: dagster', dagster.__version__)")
    instance_loads(image)


MAINTENANCE_CHECK = """
import pathlib, subprocess
import dagster_pipes
jars = sorted(path.name for path in pathlib.Path("/opt/spark/jars").glob("iceberg-*.jar"))
assert jars == ["iceberg-aws-bundle-1.12.0.jar", "iceberg-spark-runtime-4.1_2.13-1.12.0.jar"], jars
assert pathlib.Path("/opt/maintenance/spark_maintenance.py").is_file(), "the program"
subprocess.run(["/opt/spark/bin/spark-submit", "--version"], check=True)
print("images: the maintenance task holds Iceberg, Pipes", dagster_pipes.__version__ if hasattr(dagster_pipes, "__version__") else "", "and Spark")
"""

MATCHING_CHECK = """
import importlib.util
import dagster_pipes, duckdb, splink
spec = importlib.util.spec_from_file_location("train_masked_lots", "/opt/matching/train_masked_lots.py")
spec.loader.exec_module(importlib.util.module_from_spec(spec))
assert duckdb.connect().execute("SELECT 42").fetchall() == [(42,)]
print("images: the matching task holds Splink", splink.__version__, "and DuckDB", duckdb.__version__)
"""

# A lane's own task gets our programs from the code location's image (the contract's collect.task_code). A tools' image is
# checked on the checkout's own, and `handed_over` then checks the two images together.
TASK_CODE = CONTRACT["collect"]["task_code"]
TOOLS = {lane["task"]["image"]: lane["task"]["python"] for lane in CONTRACT["collect"]["lanes"].values() if "task" in lane}
CHECKOUT = ("--volume", f"{inputs.ROOT / 'platforms'}:{TASK_CODE['directory']}/platforms:ro",
            "--volume", f"{inputs.ROOT / 'platforms/foundation-platform'}:{TASK_CODE['directory']}/current:ro")

# Both tools answer with the banners the tile-bake contract pins; the bake checks them again before each run.
TILES_CHECK = """
import json, subprocess, sys
sys.path.insert(0, "/opt/foundation-platform/current/orchestration")
import boto3, dagster_pipes
from foundation_dagster import collect_lane, task_lane
for job_id, lane in task_lane.task_lanes(collect_lane.contract()).items():
    if lane.get("task", {}).get("image") == "tiles":
        assert lane["task"]["python"] == sys.executable, (job_id, sys.executable)
images = json.load(open("/opt/foundation-platform/current/config/tile-bake-containers.contract.json"))["images"]
for program, image in (("ogr2ogr", "gdal"), ("tippecanoe", "tippecanoe")):
    said = subprocess.run([program, "--version"], capture_output=True, text=True, check=True)
    assert images[image]["version_banner"] in said.stdout + said.stderr, (program, said.stdout + said.stderr)
print("images: the tiles task holds GDAL, tippecanoe and what the lane runner needs", boto3.__version__)
"""

DOCUMENTS_CHECK = """
import json, subprocess, sys
sys.path.insert(0, "/opt/foundation-platform/current/orchestration")
import boto3, dagster_pipes
from foundation_dagster import collect_lane, task_lane
for name, reader in (("complex_document_facts", "area_run"), ("media_paper_check", "paper_check")):
    lane = collect_lane.contract()["collect"]["lanes"][name]
    assert lane["task"]["python"] == lane["environment"]["PYTHON"] == sys.executable, sys.executable
    json.load(open(lane["environment"]["EXTRACTION"]))
    subprocess.run([sys.executable, "-m", f"document_text.{reader}", "--help"], capture_output=True, check=True,
                   env={"PATH": "/usr/bin", "PYTHONPATH": lane["environment"]["READER_DIR"]})
assert "H2Orestart" in subprocess.run(["unopkg", "list", "--shared"], capture_output=True, text=True, check=True).stdout
print("images: the documents task holds what the reader and the lane runner need", boto3.__version__)
"""

RAON_CHECK = """
import os
from scrapling.fetchers import DynamicSession
import foundation_provider_acquisition.raon_batch
assert os.access("/opt/raonk-2018/raonk-2018", os.X_OK), "the agent"
with DynamicSession(headless=True):
    print("images: the RAON task holds the agent, the program that brings the files and a browser that opens")
"""


def raon(image: str) -> None:
    """The task's container, then the agent's as the task definition starts it (the contract's files.task.agent):
    as its own user with an empty environment it says that it listens, and a stop ends it with status 0, for Dagster
    Pipes fails a run whose task has any container ending otherwise."""
    runs(image, "python", "-c", RAON_CHECK)
    agent = CONTRACT["collect"]["lanes"]["vworld_dataset_sweep"]["files"]["task"]["agent"]
    name = f"images-raon-agent-{os.getpid()}"
    subprocess.run(["docker", "run", "--detach", "--name", name, *OFFLINE[3:], "--user", agent["user"],
                    "--entrypoint", agent["entry_point"][0], image, *agent["entry_point"][1:]], check=True)

    def quiet(*command: str) -> subprocess.CompletedProcess:
        return subprocess.run(["docker", *command], capture_output=True, text=True, check=False)

    ready, deadline = False, time.monotonic() + AGENT_BOOT_SECONDS
    while not ready and time.monotonic() < deadline:
        time.sleep(1)
        ready = quiet("exec", name, "grep", "-q", "Opened http port", agent["ready_file"]).returncode == 0
    quiet("stop", "--time", "10", name)
    status = quiet("inspect", "--format", "{{.State.ExitCode}}", name).stdout.strip()
    said = quiet("logs", "--tail", "20", name)
    quiet("rm", "--volumes", name)
    if not ready or status != "0":
        raise SystemExit(f"FAIL images: the RAON agent {'ended ' + status if ready else 'never said that it listens'}: {redact(said.stdout + said.stderr).strip()[-600:]}")


def handed_over(images: dict[str, str]) -> None:
    """Our programs, as a task takes them from the code location's image, run on each tools' image: the same command, user
    and volume as the task definition's (infra/aws/task-lanes.tf)."""
    volume = f"images-task-code-{os.getpid()}"
    runner = f"{TASK_CODE['directory']}/current/orchestration/foundation_dagster/task_lane.py"
    try:
        hand, *arguments = TASK_CODE["command"]
        runs(images["code-location"], hand, *arguments, options=("--read-only", "--user", "0", "--volume", f"{volume}:{TASK_CODE['handed']}"))
        for name, python in TOOLS.items():
            given = ("--volume", f"{volume}:{TASK_CODE['directory']}:ro")
            runs(images[name], "foundation-outbox-publisher", "verify-lakehouse-engine-extensions", options=given)
            runs(images[name], python, "-c", f"import runpy; runpy.run_path({runner!r})", options=given)
            print(f"images: our programs run on the {name} task's tools", flush=True)
    finally:
        subprocess.run(["docker", "volume", "rm", "--force", volume], stdout=subprocess.DEVNULL, check=False)


CHECKS = {
    "code-location": code_location,
    "dagster": instance_loads,
    "maintenance": lambda image: runs(image, "python3", "-c", MAINTENANCE_CHECK),
    "matching": lambda image: runs(image, "python", "-c", MATCHING_CHECK),
    "tiles": lambda image: runs(image, "/usr/bin/python3", "-c", TILES_CHECK, options=CHECKOUT),
    "documents": lambda image: runs(image, "/usr/local/bin/python", "-c", DOCUMENTS_CHECK, options=CHECKOUT),
    "raon": raon,
    "data-api": lambda image: refuses(image, "/usr/local/bin/foundation-data-api", "<SEARCH_URL>"),
    "listing-api": lambda image: refuses(image, "/usr/local/bin/foundation-listing-api", "<FOUNDATION_PLATFORM_LISTING_API_DATABASE_URL>"),
    "member-api": lambda image: refuses(image, "/usr/local/bin/foundation-member-api", "<FOUNDATION_PLATFORM_MEMBER_API_DATABASE_URL>"),
    "runtime": lambda image: refuses(image, "/usr/local/bin/foundation-migrate", "<FOUNDATION_MIGRATOR_DATABASE_URL>"),
    # Each web's instrumentation hook reads its settings at start (web/src/server/settings.ts, apps/web/lib/env.ts).
    "console": lambda image: refuses(image, "/usr/local/bin/dawneer-console", "DAWNEER_ZITADEL_ISSUER_URL"),
    "identity": lambda image: refuses(image, "/usr/local/bin/identity-database-migrator", "<IDENTITY_MIGRATOR_DATABASE_URL>"),
    "gongzzang-web": lambda image: refuses(image, "/usr/local/bin/gongzzang-web", "Invalid environment variables"),
    # The task applies the module with these: it carries no source of its own.
    "identity-config": lambda image: runs(image, "/bin/sh", "-c",
                                          "test -s /work/main.tf && test -s /work/.terraform.lock.hcl && command -v sha256sum && tofu version"),
}

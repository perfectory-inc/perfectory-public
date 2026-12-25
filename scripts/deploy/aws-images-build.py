#!/usr/bin/env python3
"""Builds, checks and publishes the AWS images of one commit.

Runs in foundation-release-build.yml's aws-images job, on GitHub's arm64 runner, beside the release job of the same
commit, not after it (2026-12-03: waiting on it put the arm64 build ~50 minutes behind, so a merge reached AWS 2-4
hours later). The one thing it needs from the release, the amd64 publisher it joins, comes in last: the workflow's
aws-record job, after both, runs scripts/deploy/aws-images-record.py. AWS runs on Graviton, so:

- the publisher is built here for linux/arm64 with the release build's own build_image (same Dockerfile,
  same build arguments, its BuildKit cache under the release package's buildcache-publisher-arm64 tag),
  and joined with the release's own linux/amd64 publisher (built and signed by the release job, which
  the data host runs) into one index, <commit>-aws-publisher;
- the code location (orchestration/deploy/Dockerfile.aws) is built for linux/arm64 only, because only
  AWS runs it: <commit>-aws-code-location. It carries the arm64 publisher and the arm64 DuckDB extension
  files the contract pins, and before anything is pushed its publisher loads them with no network.
- the maintenance Spark task (orchestration/deploy/Dockerfile.maintenance: the stock Spark image
  with Iceberg's runtime, Dagster Pipes' external half and the procedure program, which the AWS location's
  maintenance runs start through Pipes) is built for linux/arm64 only: <commit>-aws-maintenance. Before anything
  is pushed its jars, program and Pipes are there and spark-submit answers, with no network;
- the masked-lot training task (orchestration/deploy/Dockerfile.matching: Splink on DuckDB, Dagster
  Pipes' external half and the training program, which the AWS location's matching runs start through Pipes) is built
  for linux/arm64 only: <commit>-aws-matching. Before anything is pushed its program imports Splink and DuckDB, with no
  network. Its inputs are its own three files, so a release whose commits touched none of them takes it (`--base`);
- the tiles task (orchestration/deploy/Dockerfile.aws-tiles, W135: the map tile bakes' lanes run their command in it)
  is built for linux/arm64 only on the pinned GDAL image, with tippecanoe built for this platform
  from infra/tiles/tippecanoe/Dockerfile and the publisher of this run: <commit>-aws-tiles. Before anything is
  pushed both tools answer with the tile-bake contract's banners, with no network;
- the documents task (orchestration/deploy/Dockerfile.aws-documents: the lane that reads the complexes' notices runs its
  command in it) is built for linux/arm64 only on the intelligence platform's reader image of this run, with the
  publisher and the lane runner: <commit>-aws-documents. Before anything is pushed the reader and the publisher start
  and LibreOffice lists the HWP filter, with no network;
- the Dagster image (orchestration/deploy/Dockerfile.aws-dagster: the webserver and the daemon, no
  location's code) is tagged aws-dagster-<hash of its inputs> and built only when that tag is not in the
  package yet, so its digest, and the Dagster service, stay put across code releases.
  A digest found under that tag is taken only once `gh attestation verify` shows this workflow signed it for
  an earlier commit of main and that commit's inputs hash to the same tag (a signed image of other inputs
  moved under the tag stops the build); the record names that commit for it, and this run does not sign it
  again;
- the images of the version contract that AWS runs but nobody here builds (aws-platform.contract.json
  images.mirrors: psql's postgres) are copied by their pinned digest into the release package, all
  platforms and digests preserved, so ECS pulls them from GHCR by that digest and never from Docker Hub;
- the RAON archives' task image (orchestration/deploy/Dockerfile.aws-raon) is
  linux/amd64 only, because the vendor's RAON K agent is: `--raon` builds it natively on GitHub's x86 runner (the
  release workflow's aws-raon job), on the worker's image
  (Dockerfile.raon-batch, the package contract's pinned agent) and the release's own linux/amd64 publisher, checks it
  with no network and pushes it by digest; aws-record records it (aws-images-record.py --join --raon-image) as
  <commit>-aws-raon;
- the identity configuration's runner (infra/identity-zitadel/Dockerfile: the pinned OpenTofu image with that module
  and its lock file, which the identity config task applies, so its definition carries no source) is built for
  linux/arm64 only: <commit>-aws-identity-config. Before anything is pushed it holds both files and its OpenTofu
  answers, with no network;
- the runtime image (the compose build of apps/foundation-api/Dockerfile, the same entry and build
  arguments as the release's) is built for linux/arm64 too, because AWS runs its foundation-migrate before
  every rollout: <commit>-aws-runtime. Before anything is pushed its migrator starts
  with no network and asks for its database URL.

`--check-only` (foundation-ci's aws-images-check job, by hand on a branch): the same arm64 builds, from the release package's
BuildKit cache read and never written, and the same checks with the same flags; nothing is pushed, joined, signed or
recorded, <out>/images.json names each image, and a Dagster image already in the package is not checked again.

`--base` takes an image whose inputs did not change from the newest release record on the base's first-parent line:
its inputs are what its Dockerfile copies from its context, the Dockerfile, the context's .dockerignore and the build's
definitions (image_inputs), compared with that release's commit. The code location carries the arm64 publisher, so it
is taken only with it; built on a taken publisher, it is built on that one. On main the base is the newest whole
release (the workflow's plan job), its record is taken only once `gh attestation verify` shows main's release
workflow signed it, and a taken entry keeps the commit it was signed for (as the Dagster image does), which the apply
verifies it against. On a pull request the base is its base commit: the publisher and the runtime, whose Rust builds
were 762 of the first check run's 893 seconds, are then main's, checked when main built them.

Every manifest is pushed by digest into the release package (public, so ECS pulls it anonymously) and read back, and
<out>/built.json names what this run built or took, but not the joined publisher: scripts/deploy/aws-images-record.py
joins it, writes the record and its subjects, and publishes the record once the aws-record job has attested it.

    <out>/built.json         one line: the images this run built or took, the arm64 publisher to join, the timings
"""

from __future__ import annotations

import argparse
import fnmatch
import hashlib
import importlib.util
import json
import os
import platform
import posixpath
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "orchestration" / "redaction"))
from redact import redact  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
PLATFORM_TREE = ROOT


def _record_module():
    """The record half (scripts/deploy/aws-images-record.py): the names both halves read, and the push of a manifest."""
    spec = importlib.util.spec_from_file_location("aws_images_record", ROOT / "scripts/deploy/aws-images-record.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


_record = _record_module()
TARGET, DIGEST, SCHEMA, RECORD, BUILT = _record.TARGET, _record.DIGEST, _record.SCHEMA, _record.RECORD, _record.BUILT
images_contract, push, tag_index, readable = _record.images_contract, _record.push, _record.tag_index, _record.readable
EXTENSIONS_CONTRACT = PLATFORM_TREE / "contracts" / "lakehouse" / "duckdb-extensions.contract.json"
CODE_LOCATION_DOCKERFILE = "orchestration/deploy/Dockerfile.aws"
MAINTENANCE_DOCKERFILE = "orchestration/deploy/Dockerfile.maintenance"
MATCHING_DOCKERFILE = "orchestration/deploy/Dockerfile.matching"
RAON_BATCH_DOCKERFILE = "apps/foundation-provider-acquisition-worker/Dockerfile.raon-batch"
RAON_DOCKERFILE = "orchestration/deploy/Dockerfile.aws-raon"
# The tiles task (W135, config/aws-platform.contract.json collect.lanes.<id>.task): GDAL, tippecanoe and the publisher, on
# tippecanoe built for this platform from its own Dockerfile (the pinned source commit), as the release builds it for
# the host (foundation-release-admission.py), with the release build contract's make_jobs.
TILES_DOCKERFILE = "orchestration/deploy/Dockerfile.aws-tiles"
TIPPECANOE_DOCKERFILE, TIPPECANOE_CONTEXT = "infra/tiles/tippecanoe/Dockerfile", "infra/tiles/tippecanoe"
# The documents task: the intelligence platform's notice reader (its own Dockerfile) with the publisher and the lane runner.
DOCUMENTS_DOCKERFILE = "orchestration/deploy/Dockerfile.aws-documents"
READER_DOCKERFILE, READER_CONTEXT = "apps/document-text/Dockerfile", "."
RELEASE_BUILD_CONTRACT = ROOT / "tools" / "release-build.contract.json"
# The one AWS image off Graviton (config/aws-platform.contract.json collect.lanes.vworld_dataset_sweep.files.task).
RAON_TARGET = "linux/amd64"
AGENT_PACKAGES = PLATFORM_TREE / "config" / "provider-agent-packages.contract.json"
DAGSTER_DOCKERFILE = "orchestration/deploy/Dockerfile.aws-dagster"
# Everything the Dagster image is made of (paths in the platform tree): its tag is a hash of these bytes.
DAGSTER_INPUTS = (DAGSTER_DOCKERFILE, "orchestration/deploy/requirements-aws.txt",
                  "orchestration/deploy/dagster.yaml", "orchestration/deploy/workspace.yaml")
# The release's compose image that carries the migrator (foundation-release-build.py compose_builds).
RUNTIME_IMAGE = "foundation-platform-runtime"
# The staff console (the release's compose image) and the identity runtime (identity-api, its migrator and provisioner;
# apps/identity/docker-compose.yml, not a release image), for the two services that leave the data host
# (W130, coordinator D3): <commit>-aws-console and <commit>-aws-identity. Each starts with no network and refuses, by
# the name of the setting it lacks, before anything is pushed.
CONSOLE_IMAGE = "dawneer-console"
IDENTITY_COMPOSE = "apps/identity/docker-compose.yml"
IDENTITY_SERVICE = "identity-api"
SERVICE_IMAGES = {
    "console": ("/usr/local/bin/dawneer-server", "--zitadel-issuer-url"),
    "identity": ("/usr/local/bin/identity-database-migrator", "<IDENTITY_MIGRATOR_DATABASE_URL>"),
    "gongzzang-api": ("/usr/local/bin/gongzzang-api", "DATABASE_URL"),
    # The web's instrumentation hook validates its settings at start (web/lib/env.ts).
    "gongzzang-web": ("/usr/local/bin/gongzzang-web", "Invalid environment variables"),
}
# The Gongzzang images (the platform account runs Gongzzang), relative to the platform tree. Their context is the
# repository root: shared-kernel compiles in a platform contract, and the webs' one lock is there.
GONGZZANG_BUILDS = {
    "gongzzang-api": ("gongzzang-api", "apps/gongzzang/services/gongzzang-api/Dockerfile", ".", {}),
    "gongzzang-web": ("gongzzang-web", "apps/gongzzang/web/Dockerfile", ".", {}),
}
# The identity configuration's runner (infra/identity-zitadel/Dockerfile: OpenTofu with the module and its lock file),
# which the identity config task applies with: <commit>-aws-identity-config. Before anything is pushed it holds both
# files and its OpenTofu answers, with no network.
CONFIG_IMAGE = "identity-config"
CONFIG_BUILD = (CONFIG_IMAGE, "infra/identity-zitadel/Dockerfile", "infra/identity-zitadel", {})
# A service image's start check ends here: one that serves instead of refusing must not hold the job until its timeout.
START_TIMEOUT_SECONDS = 120
# The contract's platform key for TARGET, as the publisher names its own (`<os>-<arch>` of the Rust target).
TARGET_KEY = "linux-aarch64"
# Every image check runs with no network and a host name that resolves: with --network none a container's own name
# (its id) has no address, and the JVM asks for it at start (InetAddress.getLocalHost), so spark-submit failed the
# maintenance check of release 092c53bf (2026-12-02: UnknownHostException, exit 1). localhost is in every container's
# /etc/hosts. Reproduced on the maintenance image's Spark base: exit 1 without the name, 0 with it.
OFFLINE = ("--network", "none", "--hostname", "localhost")


VERSIONS_CONTRACT = ROOT / "tools" / "technology-versions.contract.json"
# Docker Hub's official images live under library/; the version contract names them without it.
DOCKER_HUB = "docker.io/library/"


def mirror_images(repository: str) -> None:
    """Every image the contract mirrors, at `repository@<its pinned digest>`: copied once, the whole index
    byte for byte (so the digest is the contract's), and left alone when the registry already holds it."""
    images = images_contract()
    pins = json.loads(VERSIONS_CONTRACT.read_text(encoding="utf-8"))["container_images"]
    for reference in images["mirrors"]:
        digest = pins[reference]
        name, tag = reference.split(":", 1)
        target = f"{repository}@{digest}"
        present = subprocess.run(["skopeo", "inspect", "--raw", f"docker://{target}"], cwd=PLATFORM_TREE,
                                 capture_output=True, check=False)
        if present.returncode == 0 and "sha256:" + hashlib.sha256(present.stdout).hexdigest() == digest:
            print(f"aws-images: {reference} is mirrored at {target}", flush=True)
            continue
        source = f"{name if '/' in name else DOCKER_HUB + name}@{digest}"
        mirror_tag = images["mirror_tag"].replace("<repository>", name.replace("/", "-")).replace("<tag>", tag)
        run("skopeo", "copy", "--quiet", "--retry-times", "3", "--all", "--preserve-digests",
            f"docker://{source}", f"docker://{repository}:{mirror_tag}")
        if not readable(target, digest):
            raise SystemExit(f"FAIL aws-images: the mirror of {reference} is not readable as the contract's {digest}")
        print(f"aws-images: mirrored {reference} to {repository}:{mirror_tag} ({digest})", flush=True)


# What else makes an image what it is, besides what its Dockerfile copies: the release build (build_image) and its
# arguments (the admission's image builds), the pinned versions they read, and this script (the platform, the build
# contexts and the checks).
BUILD_DEFINITIONS = ("scripts/deploy/foundation-release-build.py", "scripts/deploy/foundation-release-admission.py",
                     "tools/technology-versions.contract.json", "scripts/deploy/aws-images-build.py")


def dockerfile_inputs(dockerfile: str, context: str) -> list[str]:
    """Repository paths and globs an image is built from: what its Dockerfile copies from the build context (never a
    stage's or another image's files, never a download, which the Dockerfile pins), the Dockerfile itself, the
    context's .dockerignore, the Dockerfile's own (`<Dockerfile>.dockerignore`, which BuildKit reads first) and
    BUILD_DEFINITIONS."""
    tree = PLATFORM_TREE.relative_to(ROOT).as_posix()
    base = posixpath.normpath(f"{tree}/{context}")
    inputs = [posixpath.normpath(f"{tree}/{dockerfile}"), posixpath.normpath(f"{base}/.dockerignore"),
              posixpath.normpath(f"{tree}/{dockerfile}.dockerignore"), *BUILD_DEFINITIONS]
    text = (PLATFORM_TREE / dockerfile).read_text(encoding="utf-8").replace("\\\n", " ")
    for line in text.splitlines():
        words = line.split()
        if not words or words[0].upper() not in ("COPY", "ADD") or any(word.startswith("--from=") for word in words):
            continue
        for source in words[1:-1]:
            if not source.startswith("--") and "://" not in source:
                inputs.append(posixpath.normpath(f"{base}/{source}"))
    return inputs


def touches(changed: set[str], inputs: list[str]) -> bool:
    return any(path == pattern or path.startswith(pattern.rstrip("/") + "/") or fnmatch.fnmatch(path, pattern)
               for path in changed for pattern in inputs)


def changed_since(base: str | None) -> set[str] | None:
    """The paths the change touches since `base`, generated artifacts included (change_scope's own comparison); None
    when there is no base or git cannot tell, and then every image is built."""
    if not base:
        return None
    sys.path.insert(0, str(ROOT / "scripts" / "ci"))
    import change_scope

    return change_scope.git_changed_paths(ROOT, base, "HEAD")


def identity_build() -> tuple[str, str, str, dict]:
    """(name, dockerfile, context, build arguments) of the identity runtime, relative to the platform tree, as
    foundation-release-build.py compose_builds reads a compose file."""
    import yaml

    compose = PLATFORM_TREE / IDENTITY_COMPOSE
    service = yaml.safe_load(compose.read_text(encoding="utf-8"))["services"][IDENTITY_SERVICE]
    build = service["build"] if isinstance(service["build"], dict) else {"context": service["build"]}
    context = posixpath.normpath(posixpath.join(posixpath.dirname(IDENTITY_COMPOSE), build.get("context", ".")))
    dockerfile = posixpath.join(context, build.get("dockerfile", "Dockerfile"))
    return service["image"].split(":")[0], dockerfile, context, {}


def service_builds(builds: list) -> dict[str, tuple]:
    """The record name of each service image -> its (name, dockerfile, context, build arguments)."""
    return {"console": next(entry for entry in builds if entry[0] == CONSOLE_IMAGE), "identity": identity_build(),
            **GONGZZANG_BUILDS, CONFIG_IMAGE: CONFIG_BUILD}


def image_inputs(publisher: tuple, runtime: tuple, services: dict | None = None) -> dict[str, list[str]]:
    """Each image of the record a run may take from an earlier release -> the repository paths and globs it is built
    from. The code location also carries the extension files the contract pins (fetch_extensions)."""
    return {"publisher": dockerfile_inputs(publisher[1], publisher[2]),
            "runtime": dockerfile_inputs(runtime[1], runtime[2]),
            **{name: dockerfile_inputs(entry[1], entry[2]) for name, entry in (services or {}).items()},
            "code-location": [*dockerfile_inputs(CODE_LOCATION_DOCKERFILE, "."),
                              EXTENSIONS_CONTRACT.relative_to(ROOT).as_posix(), *COSIGN_PINS],
            "maintenance": dockerfile_inputs(MAINTENANCE_DOCKERFILE, "."),
            "matching": dockerfile_inputs(MATCHING_DOCKERFILE, "."),
            "documents": [*dockerfile_inputs(DOCUMENTS_DOCKERFILE, "."), *dockerfile_inputs(READER_DOCKERFILE, READER_CONTEXT),
                          EXTENSIONS_CONTRACT.relative_to(ROOT).as_posix()],
            "tiles": [*dockerfile_inputs(TILES_DOCKERFILE, "."),
                      *dockerfile_inputs(TIPPECANOE_DOCKERFILE, TIPPECANOE_CONTEXT),
                      EXTENSIONS_CONTRACT.relative_to(ROOT).as_posix(), RELEASE_BUILD_CONTRACT.relative_to(ROOT).as_posix()]}


def raon_inputs(publisher: tuple) -> list[str]:
    """What the RAON task image is built from: the amd64 publisher it carries (the publisher's own inputs), its two
    Dockerfiles and the agent package pin."""
    return [*dockerfile_inputs(publisher[1], publisher[2]), *dockerfile_inputs(RAON_BATCH_DOCKERFILE, "."),
            *dockerfile_inputs(RAON_DOCKERFILE, "."), AGENT_PACKAGES.relative_to(ROOT).as_posix()]


def newest_record(base: str, work: Path, verified: bool) -> dict | None:
    """The newest release record on `base`'s first-parent line (as aws-stack.py newest finds it), or None. `verified`:
    only once `gh attestation verify` shows main's release workflow signed it for its commit, or the run stops."""
    spec = importlib.util.spec_from_file_location("aws_release_images", ROOT / "scripts/deploy/aws-release-images.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    images = module.images_contract()
    try:
        commits = run("git", "rev-list", "--first-parent", "--max-count=100", base, capture=True).split()
    except subprocess.CalledProcessError:
        return None
    for commit in commits:
        try:
            path = module.read_record(images, commit, work / "records")
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
            continue
        if verified:
            module.verify(images, commit, str(path))
        record = json.loads(path.read_text(encoding="utf-8"))
        if record.get("schema_version") != SCHEMA or record.get("source_commit") != commit:
            raise SystemExit(f"FAIL aws-images: the record of {commit} is not a {SCHEMA} record of that commit")
        return record
    return None


def reusable(base: str | None, inputs: dict[str, list[str]], work: Path, verified: bool = False) -> dict[str, dict]:
    """name -> the entry of the newest release record on `base`'s line, for each image whose inputs nothing touched
    since that release; each entry keeps the commit it was signed for. The code location, the tiles and the documents
    tasks are taken only with the publisher they carry."""
    if not base:
        return {}
    record = newest_record(base, work, verified)
    if record is None:
        return {}
    changed = changed_since(record["source_commit"])
    if changed is None:
        return {}
    untouched = {name for name, paths in inputs.items() if name in record["images"] and not touches(changed, paths)}
    if "publisher" not in untouched:
        untouched.discard("code-location")
        untouched.discard("tiles")
        untouched.discard("documents")
    if untouched:
        print(f"aws-images: nothing touched {', '.join(sorted(untouched))} since release "
              f"{record['source_commit'][:12]}; taking them from it", flush=True)
    return {name: {**record["images"][name], "source_commit": record["images"][name].get("source_commit",
                                                                                         record["source_commit"])}
            for name in sorted(untouched)}


def release_build():
    """The release build script as a module: its build_image and admission are the ones used here."""
    spec = importlib.util.spec_from_file_location("foundation_release_build", ROOT / "scripts/deploy/foundation-release-build.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run(*args: str, capture: bool = False) -> str:
    result = subprocess.run(args, cwd=PLATFORM_TREE, check=True, text=True,
                            stdout=subprocess.PIPE if capture else None)
    return result.stdout if capture else ""


# The pinned cosign the audit digest signs with: the one pinned fetcher, for the runner's own
# platform, which the build checks is TARGET's.
COSIGN_PINS = ("tools/cosign.env", "tools/pinned-artifacts.json")


def fetch_cosign(output: Path) -> None:
    """The pinned cosign for TARGET into `output`/cosign (the context foundation-cosign:local)."""
    machine = platform.machine().lower()
    if {"arm64": "aarch64"}.get(machine, machine) != TARGET_KEY.split("-", 1)[1]:
        raise SystemExit(f"FAIL aws-images: cosign is fetched for this runner ({machine}), not {TARGET_KEY}")
    subprocess.run([sys.executable, "-I", "-B", str(ROOT / "scripts/ci/fetch_pinned.py"), "tool", "cosign",
                    "--output", str(output / "cosign")], check=True)


def fetch_extensions(output: Path) -> list[str]:
    """Every extension file the contract pins for TARGET, through the one pinned fetcher."""
    contract = json.loads(EXTENSIONS_CONTRACT.read_text(encoding="utf-8"))
    names = []
    for distribution in contract["load_order"]:
        pin = contract["distributions"][distribution]["platforms"][TARGET_KEY]["file"]
        path = output / pin["name"]
        subprocess.run([sys.executable, "-I", "-B", str(ROOT / "scripts/ci/fetch_pinned.py"), "distribution",
                        str(EXTENSIONS_CONTRACT), distribution, "--output", str(path)], check=True)
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        if digest != pin["sha256"] or path.stat().st_size != pin["size"]:
            raise SystemExit(f"FAIL aws-images: {pin['name']} is not the file the contract pins for {TARGET_KEY}")
        names.append(pin["name"])
    return names


def loads_offline(archive: Path, config: str) -> None:
    """The code location's publisher loads its own extension files and runs its search engine with no network, and
    Dagster imports."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded code location is not {config}: {loaded.strip()}")
    run("docker", "run", "--rm", *OFFLINE, "--entrypoint", "foundation-outbox-publisher", config,
        "verify-lakehouse-engine-extensions")
    # The index lane's search engine, by the image's own user on a root it cannot write (run a551ec70, 2026-12-23: the
    # engine makes a directory where it stands, which was the image's).
    contract = json.loads((PLATFORM_TREE / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
    engine = contract["data_api"]["engine_image"]
    run("docker", "run", "--rm", *OFFLINE, "--read-only", "--tmpfs", "/tmp",
        f"--env=FOUNDATION_PLATFORM_SEARCH_INDEX_ENGINE_IMAGE={engine}",
        "--entrypoint", "foundation-outbox-publisher", config, "verify-search-engine")
    run("docker", "run", "--rm", *OFFLINE, "--entrypoint", "python", config, "-c",
        "import dagster, dagster_aws, dagster_postgres; print('aws-images: dagster', dagster.__version__)")
    instance_loads(config)


# The names infra/aws/dagster.tf gives the service, with stand-in values: the check reads the instance's
# own file and builds its run launcher with the library in the image, which reaches no network on build.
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
import os
import yaml
from dagster._core.instance.config import dagster_instance_config
from dagster._core.launcher import RunLauncher
from dagster._serdes.config_class import ConfigurableClassData
config, _ = dagster_instance_config(os.environ["DAGSTER_HOME"])
launcher = config["run_launcher"]
built = ConfigurableClassData(launcher["module"], launcher["class"], yaml.dump(launcher.get("config") or {})).rehydrate(as_type=RunLauncher)
assert built.secrets_tags == [], "the launcher would list the account's secrets"
assert built.task_role_arn == os.environ["DAGSTER_RUN_TASK_ROLE_ARN"], "a run would carry the service's role"
print("aws-images: the instance loads and its run launcher builds:", type(built).__name__)
"""


def instance_loads(config: str) -> None:
    """The image's dagster.yaml is one Dagster accepts, and its EcsRunLauncher builds with the contract's run
    prefix (dagster-aws refuses a prefix over 16 characters only when it builds the launcher: 2026-11-26 the
    live 23-character prefix would have stopped the first run on AWS)."""
    prefix = json.loads((PLATFORM_TREE / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))["dagster"]["run_task_definition_prefix"]
    environment = {**INSTANCE_ENVIRONMENT, "DAGSTER_RUN_TASK_DEFINITION_PREFIX": prefix}
    run("docker", "run", "--rm", *OFFLINE, *[f"--env={name}={value}" for name, value in environment.items()],
        "--entrypoint", "python", config, "-c", INSTANCE_CHECK)


# The maintenance Spark task in its image, with no network: Iceberg's runtime is on Spark's class path, the program and
# Dagster Pipes' external half are there, and spark-submit answers.
MAINTENANCE_CHECK = """
import pathlib, subprocess
import dagster_pipes
jars = sorted(path.name for path in pathlib.Path("/opt/spark/jars").glob("iceberg-*.jar"))
assert jars == ["iceberg-aws-bundle-1.12.0.jar", "iceberg-spark-runtime-3.5_2.12-1.12.0.jar"], jars
assert pathlib.Path("/opt/maintenance/spark_maintenance.py").is_file(), "the program"
subprocess.run(["/opt/spark/bin/spark-submit", "--version"], check=True)
print("aws-images: the maintenance task holds Iceberg, Pipes", dagster_pipes.__version__ if hasattr(dagster_pipes, "__version__") else "", "and Spark")
"""


def maintenance_loads(archive: Path, config: str) -> None:
    """The maintenance task's image holds what the Spark program needs, and Spark answers."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded maintenance image is not {config}: {loaded.strip()}")
    run("docker", "run", "--rm", *OFFLINE, "--entrypoint", "python3", config, "-c", MAINTENANCE_CHECK)


# The matching task in its image, with no network: the program loads with its Splink, DuckDB and Pipes, and DuckDB answers.
MATCHING_CHECK = """
import importlib.util
import dagster_pipes, duckdb, splink
spec = importlib.util.spec_from_file_location("train_masked_lots", "/opt/matching/train_masked_lots.py")
spec.loader.exec_module(importlib.util.module_from_spec(spec))
assert duckdb.connect().execute("SELECT 42").fetchall() == [(42,)]
print("aws-images: the matching task holds Splink", splink.__version__, "and DuckDB", duckdb.__version__)
"""


def matching_loads(archive: Path, config: str) -> None:
    """The matching task's image holds what the training program needs."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded matching image is not {config}: {loaded.strip()}")
    run("docker", "run", "--rm", *OFFLINE, "--entrypoint", "python", config, "-c", MATCHING_CHECK)


# The tiles task in its image, with no network: both tools answer with the banners the tile-bake contract pins (the bake
# checks them again before each run), the publisher starts, and the lane runner's Python has its packages.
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
subprocess.run(["foundation-outbox-publisher", "--help"], capture_output=True, check=True)
print("aws-images: the tiles task holds GDAL, tippecanoe, the publisher and the lane runner", boto3.__version__)
"""


def tiles_loads(archive: Path, config: str) -> None:
    """The tiles task's image holds what the bake runs installed, at the contract's versions."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded tiles image is not {config}: {loaded.strip()}")
    run("docker", "run", "--rm", *OFFLINE, "--entrypoint", "/usr/bin/python3", config, "-c", TILES_CHECK)


# The documents task in its image, with no network: the reader loads and prints an HWP's filter, the publisher starts, and
# the lane runner's Python has its packages.
DOCUMENTS_CHECK = """
import json, subprocess, sys
sys.path.insert(0, "/opt/foundation-platform/current/orchestration")
import boto3, dagster_pipes
from foundation_dagster import collect_lane, task_lane
lane = collect_lane.contract()["collect"]["lanes"]["complex_document_facts"]
assert lane["task"]["python"] == lane["environment"]["PYTHON"] == sys.executable, sys.executable
json.load(open(lane["environment"]["EXTRACTION"]))
subprocess.run([sys.executable, "-m", "document_text.area_run", "--help"], capture_output=True, check=True,
               env={"PATH": "/usr/bin", "PYTHONPATH": lane["environment"]["READER_DIR"]})
assert "H2Orestart" in subprocess.run(["unopkg", "list", "--shared"], capture_output=True, text=True, check=True).stdout
subprocess.run(["foundation-outbox-publisher", "--help"], capture_output=True, check=True)
print("aws-images: the documents task holds the reader, the publisher and the lane runner", boto3.__version__)
"""


def documents_loads(archive: Path, config: str) -> None:
    """The documents task's image holds the reader the lane starts."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded documents image is not {config}: {loaded.strip()}")
    run("docker", "run", "--rm", *OFFLINE, "--entrypoint", "/usr/local/bin/python", config, "-c", DOCUMENTS_CHECK)


def tippecanoe_build_args() -> dict[str, str]:
    """tippecanoe's make jobs, the release build contract's (nproc inside a CPU-quota builder counts every core)."""
    builders = json.loads(RELEASE_BUILD_CONTRACT.read_text(encoding="utf-8"))["builders"]
    return {"MAKE_JOBS": str(builders["tippecanoe"]["make_jobs"])}


def raon_build_args() -> dict[str, str]:
    """The worker image's agent package: where its bytes come from and which bytes they must be (the one pin)."""
    package = json.loads(AGENT_PACKAGES.read_text(encoding="utf-8"))["packages"]["raonk-2018"]
    if not package["url"].startswith("https://") or not re.fullmatch(r"[0-9a-f]{64}", package["sha256"]):
        raise SystemExit(f"FAIL aws-images: the RAON agent package pin in {AGENT_PACKAGES} is malformed")
    return {"RAON_DEB_URL": package["url"], "RAON_DEB_SHA256": package["sha256"]}


# The RAON archives task in its image, with no network: the agent, the worker's batch entry and the publisher are
# where the lane's command finds them, and the lane runner's own Python loads the lane, its task and Pipes.
RAON_CHECK = """
import os, subprocess, sys
sys.path.insert(0, "/opt/foundation-platform/current/orchestration")
import boto3, dagster_pipes
from foundation_dagster import collect_lane, task_lane

# The RAON task is a files task; a lane whose whole run is a task runs in the image it names (TILES_CHECK, DOCUMENTS_CHECK).
for job_id, lane in task_lane.task_lanes(collect_lane.contract()).items():
    if "task" not in lane.get("files", {}):
        continue
    assert lane["files"]["task"]["python"] == sys.executable, (job_id, sys.executable)
    entry = lane["files"]["task"]["environment"]["BATCH_ENTRYPOINT"]
    assert os.access(entry, os.X_OK), entry
assert os.access("/opt/raonk-2018/raonk-2018", os.X_OK), "the agent"
assert os.access("/usr/local/bin/foundation-outbox-publisher", os.X_OK), "the publisher"
subprocess.run(["/usr/local/bin/python", "-c", "import foundation_provider_acquisition.raon_batch"], check=True)
print("aws-images: the RAON task holds the agent, the worker, the publisher and the lane runner", boto3.__version__)
"""


def raon_loads(archive: Path, config: str) -> None:
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded RAON image is not {config}: {loaded.strip()}")
    run("docker", "run", "--rm", *OFFLINE, "--entrypoint", "/opt/lane/bin/python", config, "-c", RAON_CHECK)
    raon_agent_runs_apart(config)


# How long the agent's container may take to say it listens; the batch waits as long (raon-batch-entrypoint.sh).
AGENT_BOOT_SECONDS = 60


def raon_agent_runs_apart(config: str) -> None:
    """The agent's container as the task definition starts it (the contract's files.task.agent, W123o), with no
    network: as its own user, under env -i, the agent says in its ready file that it listens, and a stop signal ends the
    container with status 0, for Dagster Pipes fails a run whose task has any container ending otherwise."""
    contract = json.loads((PLATFORM_TREE / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
    agent = contract["collect"]["lanes"]["vworld_dataset_sweep"]["files"]["task"]["agent"]
    name = f"aws-images-raon-agent-{os.getpid()}"
    run("docker", "run", "--detach", "--name", name, *OFFLINE, "--user", agent["user"],
        "--entrypoint", agent["entry_point"][0], config, *agent["entry_point"][1:])
    ready, status = False, None
    try:
        deadline = time.monotonic() + AGENT_BOOT_SECONDS
        while not ready and time.monotonic() < deadline:
            ready = subprocess.run(["docker", "exec", name, "grep", "-q", "Opened http port", agent["ready_file"]],
                                   check=False, capture_output=True).returncode == 0
            if not ready:
                time.sleep(1)
    finally:
        subprocess.run(["docker", "stop", "--time", "10", name], check=False, capture_output=True)
        status = run("docker", "inspect", "--format", "{{.State.ExitCode}}", name, capture=True).strip()
        logs = subprocess.run(["docker", "logs", "--tail", "20", name], check=False, capture_output=True, text=True)
        subprocess.run(["docker", "rm", "--volumes", name], check=False, capture_output=True)
    if not ready:
        raise SystemExit(f"FAIL aws-images: the RAON agent's container did not say it listens within "
                         f"{AGENT_BOOT_SECONDS} s: {redact(logs.stdout + logs.stderr).strip()[-600:]}")
    if status != "0":
        raise SystemExit(f"FAIL aws-images: the RAON agent's container ended {status} on a stop, not 0")
    print("aws-images: the RAON agent runs apart, as", agent["user"], "with no environment, and stops with 0")


def raon(arguments) -> int:
    """`--raon`: the RAON archives' task image, built and checked on the x86 runner, pushed by digest unless
    --check-only, or the newest release's when nothing it is built from changed since (--base); prints {"raon": <manifest
    digest>, "publisher": <the amd64 publisher it built, or "">, "built": <whether it pushed>} and writes the subjects
    its job attests when it pushed."""
    if platform.machine().lower() not in ("x86_64", "amd64"):
        raise SystemExit("FAIL aws-images: build the RAON image on the x86 runner; it is never emulated")
    out = arguments.out
    if out.exists() and any(out.iterdir()):
        raise SystemExit(f"{out} is not empty")
    blobs = out / "blobs" / "sha256"
    blobs.mkdir(parents=True)
    build = release_build()
    release = build.admission()
    commit = run("git", "rev-parse", "HEAD", capture=True).strip()
    release.require_sha(commit)
    repository = arguments.repository
    cache_read_only = arguments.check_only or arguments.cache_read_only
    publisher_build = next(entry for entry in build.image_builds(release) if entry[0] == "publisher")
    publisher = None
    with tempfile.TemporaryDirectory(prefix="aws-raon-") as temporary:
        work = Path(temporary)
        if not arguments.check_only:
            # Nothing it is built from changed since the newest release: that release's image, which aws-record
            # records under this commit (no amd64 publisher is needed then: the publisher was taken too).
            reused = reusable(arguments.base, {"raon": raon_inputs(publisher_build),
                                               "publisher": dockerfile_inputs(publisher_build[1], publisher_build[2])},
                              work, verified=True)
            if "raon" in reused:
                print(json.dumps({"raon": reused["raon"]["linux/amd64"], "publisher": "", "built": False}))
                return 0
            # A change to the lane runner's code (orchestration/) alone: the newest release's amd64 publisher.
            if DIGEST.fullmatch(reused.get("publisher", {}).get("linux/amd64", "")):
                publisher = f"docker-image://{repository}@{reused['publisher']['linux/amd64']}"
        built_publisher = None
        if publisher is None:
            # The release build's image name, so its amd64 cache is buildcache-publisher.
            _, dockerfile, context, args = publisher_build
            built_publisher, publisher_measured = build.build_image(
                release, "publisher", dockerfile, context, args, work, blobs, repository, cache_read_only,
                platform=RAON_TARGET, cache_subjects=out / "buildcache.sha256")
            print(f"aws-images publisher-amd64: {publisher_measured['seconds']}s "
                  f"peak_memory={publisher_measured['peak_memory_bytes']} blob_bytes={publisher_measured['blob_bytes']}",
                  flush=True)
            publisher = f"oci-layout://{work / 'publisher.oci'}@{built_publisher['oci_manifest']}"
        # Its own BuildKit cache in the release package: the agent's and the browser's layers are keyed by their pins,
        # so a release whose worker image did not change asks neither the vendor's site nor the browser's CDN.
        batch, batch_measured = build.build_image(
            release, "raon-batch-amd64", RAON_BATCH_DOCKERFILE, ".", raon_build_args(), work, blobs, repository,
            cache_read_only, platform=RAON_TARGET, cache_subjects=out / "buildcache.sha256")
        image, measured = build.build_image(
            release, "raon-amd64", RAON_DOCKERFILE, ".", {}, work, blobs, platform=RAON_TARGET,
            contexts={"foundation-raon-batch:local": f"oci-layout://{work / 'raon-batch-amd64.oci'}@{batch['oci_manifest']}",
                      "foundation-outbox-publisher:local": publisher})
        for name, entry in (("raon-batch-amd64", batch_measured), ("raon-amd64", measured)):
            print(f"aws-images {name}: {entry['seconds']}s peak_memory={entry['peak_memory_bytes']} "
                  f"blob_bytes={entry['blob_bytes']}", flush=True)
        raon_loads(work / "raon-amd64.oci.tar", image["config"])
    if arguments.check_only:
        print("aws-images: built and checked the RAON image; nothing pushed", flush=True)
        return 0
    pushed = {"raon-amd64": image, **({"publisher-amd64": built_publisher} if built_publisher else {})}
    (out / "oci-layout").write_text('{"imageLayoutVersion": "1.0.0"}\n', encoding="utf-8")
    (out / "index.json").write_text(json.dumps({"schemaVersion": 2, "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [{"mediaType": build.layout_media_type(blobs, entry["oci_manifest"]), "digest": entry["oci_manifest"],
                       "size": (blobs / entry["oci_manifest"].split(":")[1]).stat().st_size,
                       "annotations": {"org.opencontainers.image.ref.name": name}} for name, entry in pushed.items()]})
        + "\n", encoding="utf-8")
    subjects = []
    for name, entry in pushed.items():
        tag = f"{repository}:{commit}-aws-{name}"
        push(out, name, entry["oci_manifest"], tag)
        subjects.append(f"{entry['oci_manifest'].split(':')[1]}  {tag}\n")
    (out / "subjects.sha256").write_text("".join(subjects), encoding="utf-8")
    print(json.dumps({"raon": image["oci_manifest"],
                      "publisher": built_publisher["oci_manifest"] if built_publisher else "", "built": True}))
    return 0


def dagster_tag(repository: str, read=lambda path: (PLATFORM_TREE / path).read_bytes()) -> str:
    """repository:aws-dagster-<the first 16 hex of the sha256 over the Dagster image's inputs, name and bytes>.
    `read` gives a path's bytes: this checkout's by default."""
    digest = hashlib.sha256()
    for path in DAGSTER_INPUTS:
        digest.update(path.encode() + b"\0" + read(path) + b"\0")
    return f"{repository}:aws-dagster-{digest.hexdigest()[:16]}"


def at_commit(commit: str):
    """A reader of the platform tree's files as `commit` holds them (fetched when the checkout is shallow)."""
    subprocess.run(["git", "fetch", "--quiet", "--no-tags", "--depth=1", "origin", commit], cwd=PLATFORM_TREE,
                   check=True, capture_output=True)
    # An image signed before the platform moved to the repository root (2027-01) was built from its old folder.
    old = "platforms/foundation-platform"
    held = subprocess.run(["git", "cat-file", "-e", f"{commit}:{old}/{DAGSTER_DOCKERFILE}"], cwd=PLATFORM_TREE,
                          check=False, capture_output=True).returncode == 0
    return lambda path: subprocess.run(["git", "show", f"{commit}:{f'{old}/' if held else ''}{path}"],
                                       cwd=PLATFORM_TREE, check=True, capture_output=True).stdout


def registry_digest(reference: str) -> str | None:
    """The manifest digest the registry holds under `reference`, or None when there is none."""
    found = subprocess.run(["skopeo", "inspect", "--raw", f"docker://{reference}"], cwd=PLATFORM_TREE,
                           capture_output=True, check=False)
    return "sha256:" + hashlib.sha256(found.stdout).hexdigest() if found.returncode == 0 else None


def attested_commit(digest: str) -> str:
    """The main commit whose release workflow signed `<images.repository>@digest` (gh attestation verify against
    the contract's repository, workflow and ref, on GitHub's runners). Anything else stops the build."""
    images = images_contract()
    repository = images["source_repository"]
    result = subprocess.run(
        ["gh", "attestation", "verify", f"oci://{images['repository']}@{digest}", "--repo", repository,
         "--signer-workflow", f"{repository}/{images['signer_workflow']}", "--source-ref", images["source_ref"],
         "--deny-self-hosted-runners", "--format", "json"],
        cwd=PLATFORM_TREE, capture_output=True, text=True, encoding="utf-8", check=False)
    if result.returncode != 0:
        raise SystemExit(f"FAIL aws-images: {digest} under the Dagster image's tag is not signed by this workflow: "
                         f"{redact(result.stderr or result.stdout).strip()[-400:]}")
    commits = sorted({entry["verificationResult"]["signature"]["certificate"]["sourceRepositoryDigest"]
                      for entry in json.loads(result.stdout)})
    if not commits or not all(re.fullmatch(r"[0-9a-f]{40}", commit) for commit in commits):
        raise SystemExit(f"FAIL aws-images: the attestation of {digest} names no source commit")
    return commits[0]


def dagster_loads(archive: Path, config: str) -> None:
    """The Dagster image reads its instance and builds its run launcher (the service runs both)."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded Dagster image is not {config}: {loaded.strip()}")
    instance_loads(config)


def service_starts(name: str, archive: Path, config: str) -> None:
    """A service image (SERVICE_IMAGES) runs on this platform: its entry point, with no setting and no network,
    refuses by the name of the setting it lacks."""
    entrypoint, expected = SERVICE_IMAGES[name]
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded {name} image is not {config}: {loaded.strip()}")
    try:
        result = subprocess.run(["docker", "run", "--rm", *OFFLINE, "--entrypoint", entrypoint, config],
                                cwd=PLATFORM_TREE, text=True, capture_output=True, check=False,
                                timeout=START_TIMEOUT_SECONDS)
    except subprocess.TimeoutExpired:
        raise SystemExit(f"FAIL aws-images: the {name} image's {entrypoint} still ran after {START_TIMEOUT_SECONDS}s "
                         "with no settings: it must refuse by the setting it lacks") from None
    if result.returncode == 0 or expected not in result.stderr + result.stdout:
        raise SystemExit(f"FAIL aws-images: the {name} image's {entrypoint} did not start as expected "
                         f"(exit {result.returncode}): {redact(result.stderr + result.stdout).strip()[-400:]}")
    print(f"aws-images: {name} {entrypoint} starts on linux/arm64", flush=True)


def config_holds(archive: Path, config: str) -> None:
    """The identity configuration's image runs on this platform: with no network it holds the module and its lock file
    where the task applies them, the sha256sum the task checks them with, and its OpenTofu answers."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded {CONFIG_IMAGE} image is not {config}: {loaded.strip()}")
    result = subprocess.run(["docker", "run", "--rm", *OFFLINE, "--entrypoint", "/bin/sh", config, "-c",
                             "test -s /work/main.tf && test -s /work/.terraform.lock.hcl && command -v sha256sum && tofu version"],
                            cwd=PLATFORM_TREE, text=True, capture_output=True, check=False)
    if result.returncode != 0 or "OpenTofu v" not in result.stdout:
        raise SystemExit(f"FAIL aws-images: the {CONFIG_IMAGE} image does not hold its module or its OpenTofu does "
                         f"not answer (exit {result.returncode}): {redact(result.stderr + result.stdout).strip()[-400:]}")
    print(f"aws-images: {CONFIG_IMAGE} holds its module and OpenTofu answers on linux/arm64", flush=True)


def migrator_starts(archive: Path, config: str) -> None:
    """The runtime image's migrator runs on this platform: with no database URL it refuses, by the setting's name
    (`<FOUNDATION_MIGRATOR_DATABASE_URL>`, its clap refusal)."""
    loaded = run("docker", "load", "--input", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    if (match.group(1) if match else None) != config:
        raise SystemExit(f"FAIL aws-images: the loaded runtime is not {config}: {loaded.strip()}")
    result = subprocess.run(["docker", "run", "--rm", *OFFLINE, "--entrypoint",
                             "/usr/local/bin/foundation-migrate", config], cwd=PLATFORM_TREE, text=True,
                            capture_output=True, check=False)
    if result.returncode == 0 or "<FOUNDATION_MIGRATOR_DATABASE_URL>" not in result.stderr + result.stdout:
        raise SystemExit(f"FAIL aws-images: the runtime's migrator did not start as expected "
                         f"(exit {result.returncode}): {redact(result.stderr + result.stdout).strip()[-400:]}")
    print("aws-images: runtime foundation-migrate starts on linux/arm64", flush=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--repository", required=True, help="ghcr.io/<owner>/<release package>")
    parser.add_argument("--check-only", action="store_true",
                        help="build and check the arm64 images from the cache read-only; push, join and sign nothing")
    parser.add_argument("--cache-read-only", action="store_true",
                        help="read main's attested build cache and write none (any ref but main, NV-8)")
    parser.add_argument("--base", help="the newest whole release (main) or the pull request's base commit; images "
                        "whose inputs nothing touched since the newest release on its line are that release's")
    parser.add_argument("--raon", action="store_true",
                        help="build the RAON archives' linux/amd64 task image on the x86 runner (the module's note)")
    arguments = parser.parse_args()
    if arguments.repository != images_contract()["repository"]:
        raise SystemExit(f"FAIL aws-images: {arguments.repository} is not the contract's images.repository")
    if arguments.raon:
        return raon(arguments)
    if platform.machine().lower() not in ("aarch64", "arm64"):
        raise SystemExit("FAIL aws-images: build on the arm64 runner; the publisher is never emulated")
    check_only = arguments.check_only
    cache_read_only = check_only or arguments.cache_read_only
    if not re.fullmatch(r"ghcr\.io/[a-z0-9._-]+/[a-z0-9._-]+", arguments.repository):
        raise SystemExit(f"FAIL aws-images: {arguments.repository} is not ghcr.io/<owner>/<package>")
    out = arguments.out
    if out.exists() and any(out.iterdir()):
        raise SystemExit(f"{out} is not empty")
    blobs = out / "blobs" / "sha256"
    blobs.mkdir(parents=True)
    build = release_build()
    release = build.admission()
    commit = run("git", "rev-parse", "HEAD", capture=True).strip()
    release.require_sha(commit)
    repository = arguments.repository
    builds = build.image_builds(release)
    publisher = next(entry for entry in builds if entry[0] == "publisher")
    runtime = next(entry for entry in builds if entry[0] == RUNTIME_IMAGE)
    services = service_builds(builds)
    with tempfile.TemporaryDirectory(prefix="aws-images-") as temporary:
        work = Path(temporary)
        extensions = work / "engine-extensions"
        extensions.mkdir()
        fetch_extensions(extensions)
        cosign = work / "cosign"
        cosign.mkdir()
        fetch_cosign(cosign)
        images, measured = {}, {}
        reused = reusable(arguments.base, image_inputs(publisher, runtime, services), work, verified=not check_only)
        if "publisher" in reused:
            publisher_context = f"docker-image://{repository}@{reused['publisher'][TARGET]}"
        else:
            _, dockerfile, context, args = publisher
            images["publisher-arm64"], measured["publisher-arm64"] = build.build_image(
                release, "publisher-arm64", dockerfile, context, args, work, blobs, repository, cache_read_only,
                platform=TARGET, cache_subjects=out / "buildcache.sha256")
            publisher_context = f"oci-layout://{work / 'publisher-arm64.oci'}@{images['publisher-arm64']['oci_manifest']}"
        if "code-location" not in reused:
            images["code-location-arm64"], measured["code-location-arm64"] = build.build_image(
                release, "code-location-arm64", CODE_LOCATION_DOCKERFILE, ".", {}, work, blobs, repository, cache_read_only,
                platform=TARGET, cache_subjects=out / "buildcache.sha256",
                contexts={"foundation-outbox-publisher:local": publisher_context,
                          "foundation-engine-extensions:local": str(extensions),
                          "foundation-cosign:local": str(cosign)})
        if "tiles" not in reused:
            tippecanoe, measured["tippecanoe-arm64"] = build.build_image(
                release, "tippecanoe-arm64", TIPPECANOE_DOCKERFILE, TIPPECANOE_CONTEXT, tippecanoe_build_args(), work,
                blobs, repository, cache_read_only, platform=TARGET, cache_subjects=out / "buildcache.sha256")
            images["tiles-arm64"], measured["tiles-arm64"] = build.build_image(
                release, "tiles-arm64", TILES_DOCKERFILE, ".", {}, work, blobs, platform=TARGET,
                contexts={"foundation-outbox-publisher:local": publisher_context,
                          "foundation-engine-extensions:local": str(extensions),
                          "foundation-tippecanoe:local": f"oci-layout://{work / 'tippecanoe-arm64.oci'}@{tippecanoe['oci_manifest']}"})
        if "documents" not in reused:
            reader, measured["reader-arm64"] = build.build_image(
                release, "reader-arm64", READER_DOCKERFILE, READER_CONTEXT, {}, work, blobs, repository,
                cache_read_only, platform=TARGET, cache_subjects=out / "buildcache.sha256")
            images["documents-arm64"], measured["documents-arm64"] = build.build_image(
                release, "documents-arm64", DOCUMENTS_DOCKERFILE, ".", {}, work, blobs, platform=TARGET,
                contexts={"foundation-outbox-publisher:local": publisher_context,
                          "foundation-engine-extensions:local": str(extensions),
                          "intelligence-document-text:local": f"oci-layout://{work / 'reader-arm64.oci'}@{reader['oci_manifest']}"})
        # Its own BuildKit cache in the release package: the Iceberg jars' layers are keyed by their checksums, so a
        # release that built them once takes them from there, not from Maven Central (which refused the runners on
        # 2026-11-19).
        if "maintenance" not in reused:
            images["maintenance-arm64"], measured["maintenance-arm64"] = build.build_image(
                release, "maintenance-arm64", MAINTENANCE_DOCKERFILE, ".", {}, work, blobs, repository, cache_read_only,
                platform=TARGET, cache_subjects=out / "buildcache.sha256")
        if "matching" not in reused:
            images["matching-arm64"], measured["matching-arm64"] = build.build_image(
                release, "matching-arm64", MATCHING_DOCKERFILE, ".", {}, work, blobs, repository, cache_read_only,
                platform=TARGET, cache_subjects=out / "buildcache.sha256")
        if "runtime" not in reused:
            _, dockerfile, context, args = runtime
            images["runtime-arm64"], measured["runtime-arm64"] = build.build_image(
                release, "runtime-arm64", dockerfile, context, args, work, blobs, repository, cache_read_only,
                platform=TARGET, cache_subjects=out / "buildcache.sha256")
        for name, (_, dockerfile, context, args) in services.items():
            if name not in reused:
                images[f"{name}-arm64"], measured[f"{name}-arm64"] = build.build_image(
                    release, f"{name}-arm64", dockerfile, context, args, work, blobs, repository, cache_read_only,
                    platform=TARGET, cache_subjects=out / "buildcache.sha256")
        dagster_reference = dagster_tag(repository)
        dagster_found = registry_digest(dagster_reference)
        dagster_built = dagster_found is None
        if dagster_built:
            images["dagster-arm64"], measured["dagster-arm64"] = build.build_image(
                release, "dagster-arm64", DAGSTER_DOCKERFILE, ".", {}, work, blobs, platform=TARGET)
        elif check_only:
            print(f"aws-images: {dagster_reference} is already in the package; a check run does not check it again",
                  flush=True)
        else:
            dagster_commit = attested_commit(dagster_found)
            if dagster_tag(repository, at_commit(dagster_commit)) != dagster_reference:
                raise SystemExit(f"FAIL aws-images: {dagster_reference} holds {dagster_found}, signed for {dagster_commit}, "
                                 "whose inputs hash to another tag: an image of other inputs was moved under it")
            print(f"aws-images: {dagster_reference} is already built from these inputs (signed for {dagster_commit}); "
                  "the service keeps it", flush=True)
        for name, entry in measured.items():
            print(f"aws-images {name}: {entry['seconds']}s peak_memory={entry['peak_memory_bytes']} "
                  f"blob_bytes={entry['blob_bytes']}", flush=True)
        if "code-location-arm64" in images:
            loads_offline(work / "code-location-arm64.oci.tar", images["code-location-arm64"]["config"])
        if "tiles-arm64" in images:
            tiles_loads(work / "tiles-arm64.oci.tar", images["tiles-arm64"]["config"])
        if "documents-arm64" in images:
            documents_loads(work / "documents-arm64.oci.tar", images["documents-arm64"]["config"])
        if "maintenance-arm64" in images:
            maintenance_loads(work / "maintenance-arm64.oci.tar", images["maintenance-arm64"]["config"])
        if "matching-arm64" in images:
            matching_loads(work / "matching-arm64.oci.tar", images["matching-arm64"]["config"])
        if "runtime-arm64" in images:
            migrator_starts(work / "runtime-arm64.oci.tar", images["runtime-arm64"]["config"])
        for name in SERVICE_IMAGES:
            if f"{name}-arm64" in images:
                service_starts(name, work / f"{name}-arm64.oci.tar", images[f"{name}-arm64"]["config"])
        if f"{CONFIG_IMAGE}-arm64" in images:
            config_holds(work / f"{CONFIG_IMAGE}-arm64.oci.tar", images[f"{CONFIG_IMAGE}-arm64"]["config"])
        if dagster_built:
            dagster_loads(work / "dagster-arm64.oci.tar", images["dagster-arm64"]["config"])
    if check_only:
        # What this run holds, for the flow through them (e2e/run.sh): the loaded image, or the release's own by digest.
        (out / "images.json").write_text(json.dumps(
            {name.removesuffix("-arm64"): image["config"] for name, image in images.items()}
            | {name: f"{repository}@{entry[TARGET]}" for name, entry in reused.items()}, indent=2) + "\n", encoding="utf-8")
        print(f"aws-images: built and checked {', '.join(sorted(images)) or 'nothing'}; "
              f"taken from main's release: {', '.join(sorted(reused)) or 'none'}; nothing pushed", flush=True)
        return 0
    # One OCI layout over the kept blobs, each manifest named, as the release's own (release-push.sh).
    (out / "oci-layout").write_text('{"imageLayoutVersion": "1.0.0"}\n', encoding="utf-8")
    (out / "index.json").write_text(json.dumps({"schemaVersion": 2, "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [{"mediaType": build.layout_media_type(blobs, image["oci_manifest"]), "digest": image["oci_manifest"],
                       "size": (blobs / image["oci_manifest"].split(":")[1]).stat().st_size,
                       "annotations": {"org.opencontainers.image.ref.name": name}} for name, image in images.items()]}) + "\n",
        encoding="utf-8")
    for name, image in images.items():
        push(out, name, image["oci_manifest"], f"{repository}:{commit}-aws-{name}")
    entries = {name: entry for name, entry in reused.items() if name != "publisher"}
    for name in ("code-location", "maintenance", "matching", "tiles", "documents", "runtime", *SERVICE_IMAGES, CONFIG_IMAGE):
        if name not in reused:
            tag = f"{repository}:{commit}-aws-{name}"
            entries[name] = {"tag": tag, "digest": tag_index(tag, f"{repository}@{images[f'{name}-arm64']['oci_manifest']}"), "platforms": [TARGET],
                             TARGET: images[f"{name}-arm64"]["oci_manifest"]}
    mirror_images(repository)
    if dagster_built:
        dagster_found = tag_index(dagster_reference, f"{repository}@{images['dagster-arm64']['oci_manifest']}")
        dagster_commit = commit
    # The digest read once; its signature is its source commit's (this one when this run built it).
    entries["dagster"] = {"tag": dagster_reference, "digest": dagster_found, "platforms": [TARGET],
                          "source_commit": dagster_commit}
    # The publisher both platforms run is joined by aws-images-record.py, once the release job has built the amd64 one.
    publisher_entry = reused.get("publisher") or {TARGET: images["publisher-arm64"]["oci_manifest"]}
    (out / BUILT).write_text(json.dumps({"schema_version": SCHEMA, "source_commit": commit, "publisher": publisher_entry,
                                         "images": entries, "measured": measured},
                                        sort_keys=True, separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"aws-images: built {', '.join(sorted(images)) or 'nothing'}; "
          f"taken from release: {', '.join(sorted(reused)) or 'none'}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())

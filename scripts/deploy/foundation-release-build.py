#!/usr/bin/env python3
"""Build one Foundation release in CI, as content-addressed blobs and one manifest (root ADR-0276 §2, stage R1).

    foundation-release-build.py --out <dir> [--cache-ref <registry repository>]

Runs on a GitHub-hosted runner from a checkout of the commit it builds; nothing here holds a
credential. It builds what the server's release admission builds today, from the same definitions,
read from foundation-release-admission.py rather than repeated (its images, the Spark image and the
engine's packages for the jars), and also every image a compose file builds (foundation-api and the
recovery Postgres, which the server builds outside admission today), and the DuckDB extension files
the engine contract pins, which this release's publisher must load with no network. It writes:

    <dir>/manifest.json            foundation-platform.release_manifest.v1
    <dir>/blobs/sha256/<digest>    every file, jar and OCI blob the manifest names, once
    <dir>/subjects.sha256          the manifest and every blob, for the provenance attestation
    <dir>/measurements.json        seconds, peak memory and bytes per build (not signed)
    <dir>/buildcache.sha256        the build-cache manifests this run pushed (main only), which the
                                   workflow attests so the next build imports only those (NV-8)

The workflow (.github/workflows/foundation-release-build.yml) signs subjects.sha256 with a
Sigstore keyless SLSA provenance attestation; the server will verify it before it installs anything
(stage R2). Until stage R3 the server keeps building for itself and nothing reads these.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import importlib.util
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PLATFORM = ROOT / "platforms" / "foundation-platform"
# The shared redaction of what a subprocess printed (orchestration/dags/redact.py, W130).
sys.path.insert(0, str(PLATFORM / "orchestration" / "dags"))
from redact import redact  # noqa: E402
SCHEMA = "foundation-platform.release_manifest.v1"
# Compose files whose `build:` entries are images the runtime starts; an image two files build from
# one Dockerfile (the publisher) is built once.
# Outside the platform tree: the Dawneer console's (root ADR-0434) with its source, the intelligence
# document jobs' (root ADR-0477 §6) in platforms/, beside both platforms it reads, and the verification
# image host crate tests run in (root ADR-0601) at the repository root, beside the toolchain pin it copies.
COMPOSE_FILES = ("docker-compose.yml", "compose.recovery.yml", "compose.lakehouse.yml", "compose.orchestration.yml",
                 "../../consoles/dawneer/compose.yml", "../compose.document-jobs.yml",
                 "../../compose.verify-image.yml")
FILE_MODES = {"foundation-outbox-publisher": "0555"}
JAR_MODE = "0444"
EXTENSION_MODE = "0444"


def admission():
    """The server's admission module: the one place the release's builds are defined."""
    path = ROOT / "scripts" / "deploy" / "foundation-release-admission.py"
    spec = importlib.util.spec_from_file_location("foundation_release_admission", path)
    module = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode = True
    spec.loader.exec_module(module)
    return module


def run(*args: str, cwd: Path = PLATFORM, capture: bool = False, env: dict[str, str] | None = None,
        keep: bool = False) -> str:
    """`keep` prints the output as it comes, redacted, and keeps its end (both streams) on the CalledProcessError a
    failure raises, as `output`, so the caller can tell one failure from another."""
    if keep:
        tail: collections.deque[str] = collections.deque(maxlen=200)
        with subprocess.Popen(list(args), cwd=cwd, env=env, text=True, errors="replace", stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT) as process:
            for line in process.stdout:
                shown = redact(line)
                sys.stdout.write(shown)
                tail.append(shown)
        sys.stdout.flush()
        if process.returncode:
            raise subprocess.CalledProcessError(process.returncode, list(args), output="".join(tail))
        return ""
    result = subprocess.run(list(args), cwd=cwd, check=True, text=True, env=env,
                            stdout=subprocess.PIPE if capture else None)
    return result.stdout if capture else ""


def sha256_of(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def compose_builds() -> list[tuple[str, str, str]]:
    """(name, dockerfile, context) of every image a runtime compose file builds, relative to the platform."""
    # Read as YAML, not through `docker compose config`: Compose versions differ in what they parse
    # without the runtime's environment (the runner's refused the Spark volume's interpolation).
    import yaml

    found = []
    for compose in COMPOSE_FILES:
        services = yaml.safe_load((PLATFORM / compose).read_text(encoding="utf-8")).get("services", {})
        for service in services.values():
            build = service.get("build")
            if not build:
                continue
            if isinstance(build, str):
                build = {"context": build}
            base = (PLATFORM / compose).parent
            context = Path(os.path.relpath((base / build.get("context", ".")).resolve(), PLATFORM.resolve())).as_posix()
            dockerfile = (Path(context) / build.get("dockerfile", "Dockerfile")).as_posix()
            name = service["image"].split(":")[0].split("/")[-1]
            found.append((name, dockerfile, context))
    return found


def image_builds(release) -> list[tuple[str, str, str, dict]]:
    """Admission's images first (with their contract's build arguments), then compose's, one per Dockerfile."""
    limits = release.build_limits()
    builds, dockerfiles = [], set()
    for name, _tag, dockerfile, context in release.RELEASE_IMAGES:
        builds.append((name, dockerfile, context, limits[name].get("build_args", {})))
        dockerfiles.add(dockerfile)
    for name, dockerfile, context in compose_builds():
        if dockerfile not in dockerfiles:
            builds.append((name, dockerfile, context, {}))
            dockerfiles.add(dockerfile)
    return builds


def base_images(dockerfile: Path) -> list[str]:
    return sorted({match for match in re.findall(r"(?im)^FROM\s+(?:--\S+\s+)*(\S+@sha256:[0-9a-f]{64})",
                                                    dockerfile.read_text(encoding="utf-8"))})


def peak_memory(builder: str) -> int | None:
    """The build container's peak memory (cgroup v2), when the host exposes it."""
    try:
        container = run("docker", "inspect", "--format", "{{.Id}}", f"buildx_buildkit_{builder}0", capture=True).strip()
    except subprocess.CalledProcessError:
        return None
    for path in (f"/sys/fs/cgroup/system.slice/docker-{container}.scope/memory.peak",
                 f"/sys/fs/cgroup/docker/{container}/memory.peak"):
        try:
            return int(Path(path).read_text())
        except (OSError, ValueError):
            continue
    return None


def keep_blob(source: Path, blobs: Path) -> tuple[str, int]:
    digest = sha256_of(source)
    target = blobs / digest
    if not target.exists():
        shutil.copyfile(source, target)
    return f"sha256:{digest}", source.stat().st_size


def cache_signer() -> dict:
    """Who signs a buildcache manifest: the signer of the release images (aws-platform.contract.json `images`)."""
    images = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))["images"]
    return {key: images[key] for key in ("source_repository", "signer_workflow", "source_ref")}


def signed_cache(cache_ref: str, name: str) -> str | None:
    """`<cache_ref>@<digest>` of buildcache-<name> when main's release workflow attested that digest; None builds cold.

    NV-8 (security review, 2026-12-03): the package takes a push from any ref's workflow, and BuildKit reuses an
    imported cache's layers as they are, so a cache another ref wrote would become a layer of a signed release.
    Only a digest main attested is imported (by digest: BuildKit's registry importer resolves `name@digest`,
    https://github.com/moby/buildkit/blob/master/cache/remotecache/registry/registry.go); no tag, another
    digest or no attestation is a cold build, which costs time and nothing else (root ADR-0276 §14).
    """
    tag = f"{cache_ref}:buildcache-{name}"
    found = subprocess.run(["skopeo", "inspect", "--raw", f"docker://{tag}"], capture_output=True, check=False)
    if found.returncode != 0:
        print(f"release-build {name}: no {tag}; a cold build", flush=True)
        return None
    digest = f"sha256:{hashlib.sha256(found.stdout).hexdigest()}"
    signer = cache_signer()
    verified = subprocess.run(
        ["gh", "attestation", "verify", f"oci://{cache_ref}@{digest}", "--repo", signer["source_repository"],
         "--signer-workflow", f"{signer['source_repository']}/{signer['signer_workflow']}",
         "--source-ref", signer["source_ref"], "--deny-self-hosted-runners"],
        capture_output=True, text=True, check=False)
    if verified.returncode != 0:
        print(f"::warning::release-build {name}: {tag} is {digest}, which main's release workflow did not attest; "
              "a cold build", flush=True)
        return None
    return f"{cache_ref}@{digest}"


def push_cache(cache_ref: str, name: str, exported: Path, subjects: Path) -> None:
    """Pushes the cache BuildKit exported to `exported` as buildcache-<name>, and adds its manifest digest to
    `subjects`, which the workflow attests. The digest is the one exported here, never read back from the tag,
    which another ref's workflow could move in between."""
    index = exported / "index.json"
    if not index.is_file():  # ignore-error=true: a failed export costs the next build its cache, not this one
        print(f"::warning::release-build {name}: BuildKit exported no cache", flush=True)
        return
    manifests = json.loads(index.read_text(encoding="utf-8"))["manifests"]
    if len(manifests) != 1:
        raise ValueError(f"{name}: expected one cache manifest, the export has {len(manifests)}")
    pushed = exported.parent / f"{exported.name}.pushed"
    try:
        run("skopeo", "copy", "--quiet", "--retry-times", "3", "--preserve-digests", "--digestfile", str(pushed),
            f"oci:{exported}", f"docker://{cache_ref}:buildcache-{name}")
    except subprocess.CalledProcessError:  # a cache that cannot be written costs the next build its cache, not this one
        print(f"::warning::release-build {name}: buildcache-{name} was not pushed; the next build is cold", flush=True)
        return
    digest = pushed.read_text(encoding="utf-8").strip()
    if digest != manifests[0]["digest"]:
        raise ValueError(f"{name}: the cache went up as {digest}, not the exported {manifests[0]['digest']}")
    with subjects.open("a", encoding="utf-8") as file:
        file.write(f"{digest.split(':', 1)[1]}  buildcache-{name}\n")


# CI's compiler cache inside BuildKit (root ADR-0294 path B, W126d). A Dockerfile that declares the empty stage
# `FROM scratch AS sccache` gets the pinned sccache in its place on every build here, so main's and a pull request's
# layers keep one cache key (a named build context replaces a stage of its name: moby/buildkit v0.33.0
# frontend/dockerfile/dockerfile2llb/convert.go). When the job holds the store's key pair, the settings come in as the
# BuildKit secret `sccache`, whose value, or absence, is never part of a layer's key; the Dockerfile's RUN sources it.
# Only a build that writes the BuildKit cache (main, NV-8) writes the store; the store's own write key is main's alone.
# 2026-12-03: the publisher's dependency layer, rebuilt whole on any Cargo.lock change, was 26 of its 35 minutes, the
# bundled DuckDB C++ ~17 of them (cc-rs takes RUSTC_WRAPPER=sccache as its C/C++ compiler wrapper too).
SCCACHE_STAGE = re.compile(r"^FROM\s+scratch\s+AS\s+sccache\s*$", re.MULTILINE | re.IGNORECASE)
SCCACHE_SECRETS = ("SCCACHE_R2_ENDPOINT", "CI_SCCACHE_ACCESS_KEY_ID", "CI_SCCACHE_SECRET_ACCESS_KEY")
SCCACHE_PINS = ROOT / "tools" / "sccache.env"
SCCACHE_BINARY = "/opt/sccache/sccache"


def sccache_context(work: Path) -> Path:
    """A directory holding this machine's pinned sccache, fetched once a run (root ADR-0197). Never emulated: the
    machine is the target (aws-images builds arm64 on the arm64 runner)."""
    context = work / "sccache-context"
    if not (context / "sccache").is_file():
        context.mkdir(parents=True, exist_ok=True)
        archive = work / "sccache.tar.gz"
        run(sys.executable, str(ROOT / "scripts" / "ci" / "fetch_pinned.py"), "tool", "sccache", "--output", str(archive),
            cwd=ROOT)
        with tarfile.open(archive) as tar:
            [member] = [entry for entry in tar.getmembers() if entry.isfile() and entry.name.endswith("/sccache")]
            member.name = "sccache"
            tar.extract(member, context, filter="data")
        (context / "sccache").chmod(0o755)
    return context


def sccache_settings(writes: bool) -> str | None:
    """What the Dockerfile's RUN sources from the secret `sccache`, or None when the job holds no key pair (a fork's pull
    request, a build by hand): it then compiles as before."""
    values = {name: os.environ.get(name, "") for name in SCCACHE_SECRETS}
    if not all(values.values()):
        return None
    pins = dict(line.split("=", 1) for line in SCCACHE_PINS.read_text(encoding="utf-8").splitlines()
                if line and not line.startswith("#"))
    settings = {"SCCACHE_BUCKET": pins["SCCACHE_BUCKET"], "SCCACHE_REGION": "auto",
                "SCCACHE_S3_KEY_PREFIX": f"{pins['SCCACHE_KEY_PREFIX']}/release",
                "SCCACHE_ENDPOINT": values["SCCACHE_R2_ENDPOINT"],
                "SCCACHE_S3_RW_MODE": "READ_WRITE" if writes else "READ_ONLY",
                "AWS_ACCESS_KEY_ID": values["CI_SCCACHE_ACCESS_KEY_ID"],
                "AWS_SECRET_ACCESS_KEY": values["CI_SCCACHE_SECRET_ACCESS_KEY"],
                "RUSTC_WRAPPER": SCCACHE_BINARY}
    return "".join(f"export {name}={shlex.quote(value)}\n" for name, value in settings.items())


# What BuildKit prints when the registry refuses a layer of the imported cache it already counted on. The
# importer reads the cache's manifest at the start and fetches a cached layer only when a step needs it, so a
# refusal then fails the build instead of costing it the cache. 2026-12-10 15:49Z the release build 48579365714
# had compiled the publisher when ghcr.io refused the job's token for the final image's cached layers:
#   failed to copy: httpReadSeeker: failed open: failed to authorize: failed to fetch oauth token: denied: denied
# (containerd's registry resolver: https://github.com/containerd/containerd/blob/main/core/remotes/docker/authorizer.go).
CACHE_REFUSED = re.compile(r"failed to authorize|failed to fetch (?:oauth|anonymous) token")


def build_image(release, name: str, dockerfile: str, context: str, args: dict, work: Path, blobs: Path,
                cache_ref: str | None = None, cache_read_only: bool = False, *, platform: str | None = None,
                contexts: dict[str, str] | None = None, cache_subjects: Path | None = None) -> tuple[dict, dict]:
    """One image as an archive: its OCI blobs kept, its manifest and config digests returned.

    `platform` builds for another platform than the runner's default (the AWS images, root ADR-0619
    §7, build linux/arm64 on GitHub's arm64 runner); `contexts` are BuildKit's named build contexts.
    A build that writes the cache (`cache_ref`, not `cache_read_only`) pushes it and records its digest in
    `cache_subjects` for the workflow's attestation.
    """
    builder = f"foundation-release-{name}"
    archive = work / f"{name}.oci.tar"
    imported = signed_cache(cache_ref, name) if cache_ref else None
    writes = bool(cache_ref) and not cache_read_only
    if writes and cache_subjects is None:
        raise ValueError(f"{name}: a build that writes the cache needs the file its digest is attested from")
    exported = work / f"cache-{name}"
    contexts, environment, secrets = dict(contexts or {}), None, ()
    if SCCACHE_STAGE.search((PLATFORM / dockerfile).read_text(encoding="utf-8")):
        contexts["sccache"] = str(sccache_context(work))
        settings = sccache_settings(writes)
        if settings is not None:
            environment = {**os.environ, "PERFECTORY_SCCACHE_SETTINGS": settings}
            secrets = ("--secret", "id=sccache,env=PERFECTORY_SCCACHE_SETTINGS")
        print(f"release-build {name}: sccache {'off (no key)' if settings is None else 'read-write' if writes else 'read-only'}",
              flush=True)
    run("docker", "buildx", "create", "--name", builder, "--driver", "docker-container",
        "--driver-opt", f"image={release.BUILDKIT_IMAGE}")
    started = time.monotonic()

    def buildx(cache: str | None) -> None:
        run("docker", "buildx", "build", "--builder", builder, "--pull", "--provenance=false", "--sbom=false",
            *(arg for key, value in args.items() for arg in ("--build-arg", f"{key}={value}")),
            *(("--platform", platform) if platform else ()),
            *(arg for key, value in contexts.items() for arg in ("--build-context", f"{key}={value}")),
            *secrets,
            # Every layer of every stage (mode=max), so cargo-chef's dependency layer survives the run;
            # a cache that cannot be read or written only costs a full build (root ADR-0276 §14).
            *(("--cache-from", f"type=registry,ref={cache}") if cache else ()),
            # A pull request's dry run, and any ref but main, reads main's cache and never writes it (root
            # ADR-0345): what another ref built must not become a layer a signed release on main is made of.
            *(("--cache-to", f"type=local,dest={exported},mode=max,image-manifest=true,oci-mediatypes=true,"
               "ignore-error=true") if writes else ()),
            # The docker exporter writes the OCI layout (index.json, blobs/sha256) and Docker's
            # manifest.json in one archive: `docker load` reads it, and the blobs are the OCI ones.
            "--output", f"type=docker,dest={archive}", "-f", dockerfile, context, env=environment, keep=True)

    try:
        try:
            buildx(imported)
        except subprocess.CalledProcessError as failed:
            # A cache that cannot be read only costs a full build (root ADR-0276 §14), also when the registry refuses
            # its layers after the build counted on them: once more, without it. Any other failure is the build's own.
            if imported is None or not CACHE_REFUSED.search(failed.output or ""):
                raise
            print(f"::warning::release-build {name}: the registry refused the layers of {imported}; "
                  "built again without the cache", flush=True)
            buildx(None)
        seconds = round(time.monotonic() - started)
        memory = peak_memory(builder)
    finally:
        run("docker", "buildx", "rm", builder)
    if writes:
        push_cache(cache_ref, name, exported, cache_subjects)
        shutil.rmtree(exported, ignore_errors=True)
    layout = work / f"{name}.oci"
    with tarfile.open(archive) as tar:
        tar.extractall(layout, filter="data")
    index = json.loads((layout / "index.json").read_text(encoding="utf-8"))
    if len(index["manifests"]) != 1:
        raise ValueError(f"{name}: expected one image manifest, the archive has {len(index['manifests'])}")
    manifest_digest = index["manifests"][0]["digest"]
    manifest = json.loads((layout / "blobs" / "sha256" / manifest_digest.split(":")[1]).read_text(encoding="utf-8"))
    total = 0
    for blob in (layout / "blobs" / "sha256").iterdir():
        digest, size = keep_blob(blob, blobs)
        if digest != f"sha256:{blob.name}":
            raise ValueError(f"{name}: OCI blob {blob.name} is not named by its sha256")
        total += size
    record = {"oci_manifest": manifest_digest, "config": manifest["config"]["digest"]}
    measured = {"seconds": seconds, "peak_memory_bytes": memory, "blob_bytes": total,
                "base_images": base_images(PLATFORM / dockerfile)}
    return record, measured


def publisher_binary(archive: Path, config_digest: str, out: Path) -> None:
    """The executable from the publisher image, through docker so the image ID is checked too."""
    loaded = run("docker", "load", "-i", str(archive), capture=True)
    match = re.search(r"Loaded image ID: (sha256:[0-9a-f]{64})", loaded)
    image = match.group(1) if match else run("docker", "image", "inspect", "--format", "{{.Id}}",
                                             loaded.strip().rsplit(" ", 1)[-1], capture=True).strip()
    if image != config_digest:
        raise ValueError(f"the loaded publisher image {image} is not its config {config_digest}")
    container = run("docker", "create", image, capture=True).strip()
    try:
        run("docker", "cp", f"{container}:/usr/local/bin/foundation-outbox-publisher", str(out))
    finally:
        run("docker", "rm", container, capture=True)


def resolve_jars(release, ivy: Path) -> list[Path]:
    """The engine's packages as the server resolves them: spark-submit in the pinned Spark image
    (tools/container-images.env SPARK_IMAGE, held equal to compose.lakehouse.yml's by the image guard).

    scripts/ci/spark-packages.sh resolves them in `ivy` with no network when the directory already
    holds them (CI restores it from the cache main saved), and from Maven Central otherwise.
    """
    packages = release.engine_packages(PLATFORM)
    run("bash", str(ROOT / "scripts" / "ci" / "spark-packages.sh"), str(ivy), packages)
    jars = sorted((ivy / "jars").glob("*.jar"))
    if not jars or any(jar.is_symlink() or not jar.is_file() for jar in jars):
        raise ValueError("the dependency resolver produced no jars or a non-regular one")
    return jars


def engine_extensions(release, work: Path) -> list[tuple[Path, str]]:
    """The DuckDB extension files the release's contract pins (root ADR-0559 §6), fetched by the one
    pinned fetcher of this commit and held to the contract: (path, artifact name)."""
    fetched = work / "engine-extensions"
    fetched.mkdir()
    release.fetch_engine_extensions(PLATFORM, fetched, fetcher=ROOT / "scripts" / "ci" / "fetch_pinned.py",
                                    environment=dict(os.environ))
    release.require_engine_extensions(PLATFORM, fetched)
    return [(fetched / name, name) for name in release.engine_extensions(PLATFORM)]


def extensions_load_offline(tree: Path, publisher_image: str) -> None:
    """This release's publisher loads this release's extension files with no network, before anything
    is signed: the files are where the executable looks (beside it), they are builds for its DuckDB,
    and nothing is fetched to load them. A release that fails here would fail in front of a running job."""
    run("docker", "run", "--rm", "--network", "none", "--user", f"{os.getuid()}:{os.getgid()}",
        "--mount", f"type=bind,src={tree},dst=/release,readonly",
        "--entrypoint", "/release/foundation-outbox-publisher", publisher_image, "verify-lakehouse-engine-extensions")


def generated_paths() -> tuple[str, ...]:
    """The artifacts the declared definitions generate (scripts/catalog/declared_definitions.py), as
    repository paths; this checkout holds them (CI generates them after its checkout, root ADR-0418)."""
    path = ROOT / "scripts" / "catalog" / "declared_definitions.py"
    spec = importlib.util.spec_from_file_location("declared_definitions", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return tuple(module.GENERATED)


def layout_media_type(blobs: Path, digest: str) -> str:
    return json.loads((blobs / digest.split(":")[1]).read_text(encoding="utf-8"))["mediaType"]


def toolchain() -> str:
    match = re.search(r'(?m)^channel\s*=\s*"([^"]+)"', (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))
    if not match:
        raise ValueError("rust-toolchain.toml names no channel")
    return match.group(1)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--cache-ref", help="registry repository whose buildcache-<image> tags hold the build cache")
    parser.add_argument("--cache-read-only", action="store_true",
                        help="read the build cache and write none (a pull request's dry run, root ADR-0345)")
    parser.add_argument("--ivy-cache", type=Path,
                        help="Ivy directory kept between runs; the jars resolve from it with no network when it holds them")
    arguments = parser.parse_args()
    out = arguments.out
    if out.exists() and any(out.iterdir()):
        raise SystemExit(f"{out} is not empty")
    blobs = out / "blobs" / "sha256"
    blobs.mkdir(parents=True)
    release = admission()
    commit = run("git", "rev-parse", "HEAD", cwd=ROOT, capture=True).strip()
    release.require_sha(commit)
    images, measured, files, generated = {}, {}, {}, {}
    with tempfile.TemporaryDirectory(prefix="release-build-") as temporary:
        work = Path(temporary)
        for name, dockerfile, context, args in image_builds(release):
            images[name], measured[name] = build_image(release, name, dockerfile, context, args, work, blobs,
                                                         arguments.cache_ref, arguments.cache_read_only,
                                                         cache_subjects=out / "buildcache.sha256")
            print(f"release-build {name}: {measured[name]['seconds']}s peak_memory={measured[name]['peak_memory_bytes']} "
                  f"blob_bytes={measured[name]['blob_bytes']}", flush=True)
        binary = work / "foundation-outbox-publisher"
        publisher_binary(work / "publisher.oci.tar", images["publisher"]["config"], binary)
        started = time.monotonic()
        jars = resolve_jars(release, arguments.ivy_cache or work / "ivy")
        measured["jars"] = {"seconds": round(time.monotonic() - started)}
        # The executable and the jars travel as one image of files (`FROM scratch`), so the registry
        # holds them as it holds the images; the manifest names each file's own digest as well.
        tree = work / "files"
        (tree / "jars").mkdir(parents=True)
        started = time.monotonic()
        extensions = engine_extensions(release, work)
        for path, name, mode in [(binary, "foundation-outbox-publisher", FILE_MODES["foundation-outbox-publisher"]),
                                 *((jar, f"jars/{jar.name}", JAR_MODE) for jar in jars),
                                 *((path, name, EXTENSION_MODE) for path, name in extensions)]:
            (tree / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, tree / name)
            (tree / name).chmod(int(mode, 8))
            files[name] = {"sha256": f"sha256:{sha256_of(path)}", "size": path.stat().st_size, "mode": mode}
        extensions_load_offline(tree, images["publisher"]["config"])
        measured["engine_extensions"] = {"seconds": round(time.monotonic() - started), "files": len(extensions),
                                         "bytes": sum(path.stat().st_size for path, _ in extensions)}
        (work / "files.Dockerfile").write_text("FROM scratch\nCOPY . /\n", encoding="utf-8")
        images["files"], measured["files"] = build_image(release, "files", str(work / "files.Dockerfile"), str(tree), {},
                                                         work, blobs)
        # The generated artifacts travel as their own image of files, at their repository paths, each
        # named by its digest in the manifest (root ADR-0419): the host installs these bytes and
        # renders nothing, so the host's generator and the release's can never disagree.
        generated_tree = work / "generated"
        for name in generated_paths():
            source = ROOT / name
            if not source.is_file() or source.is_symlink():
                raise ValueError(f"{name} is not generated in this checkout; run scripts/ci/generate-declared.sh")
            (generated_tree / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, generated_tree / name)
            (generated_tree / name).chmod(0o444)
            generated[name] = {"sha256": f"sha256:{sha256_of(source)}", "size": source.stat().st_size}
        (work / "generated.Dockerfile").write_text("FROM scratch\nCOPY . /\n", encoding="utf-8")
        images["generated"], measured["generated"] = build_image(
            release, "generated", str(work / "generated.Dockerfile"), str(generated_tree), {}, work, blobs)
    manifest = {
        "schema_version": SCHEMA,
        "source_commit": commit,
        "workflow": ".github/workflows/foundation-release-build.yml",
        "run_url": (f"{os.environ['GITHUB_SERVER_URL']}/{os.environ['GITHUB_REPOSITORY']}/actions/runs/"
                    f"{os.environ['GITHUB_RUN_ID']}" if os.environ.get("GITHUB_RUN_ID") else None),
        "toolchain": {"rust": toolchain(), "buildkit": release.BUILDKIT_IMAGE,
                      "base_images": sorted({image for entry in measured.values() for image in entry.get("base_images", [])})},
        "files": dict(sorted(files.items())),
        "generated": dict(sorted(generated.items())),
        "images": images,
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    named = {f"sha256:{blob.name}" for blob in blobs.iterdir()}
    wanted = {d for image in images.values() for d in image.values()}
    if not wanted <= named:
        raise ValueError(f"the manifest names blobs that were not kept: {sorted(wanted - named)}")
    # One OCI layout over the blobs, each image named, so the exact bytes built here are what the
    # registry receives (scripts/ci/release-push.sh, skopeo --preserve-digests).
    (out / "oci-layout").write_text('{"imageLayoutVersion": "1.0.0"}\n', encoding="utf-8")
    index = {"schemaVersion": 2, "mediaType": "application/vnd.oci.image.index.v1+json", "manifests": [
        {"mediaType": layout_media_type(blobs, image["oci_manifest"]), "digest": image["oci_manifest"],
         "size": (blobs / image["oci_manifest"].split(":")[1]).stat().st_size,
         "annotations": {"org.opencontainers.image.ref.name": name}} for name, image in images.items()]}
    (out / "index.json").write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8")
    subjects = [f"{sha256_of(out / 'manifest.json')}  manifest.json",
                *(f"{blob.name}  blobs/sha256/{blob.name}" for blob in sorted(blobs.iterdir())),
                *(f"{entry['sha256'].split(':')[1]}  files/{name}" for name, entry in sorted(files.items())),
                *(f"{entry['sha256'].split(':')[1]}  generated/{name}" for name, entry in sorted(generated.items()))]
    (out / "subjects.sha256").write_text("\n".join(subjects) + "\n", encoding="utf-8")
    measured["total"] = {"blobs": len(named), "blob_bytes": sum(blob.stat().st_size for blob in blobs.iterdir())}
    (out / "measurements.json").write_text(json.dumps(measured, indent=2) + "\n", encoding="utf-8")
    print(f"release-build {commit}: {len(named)} blobs, {measured['total']['blob_bytes']} bytes", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())

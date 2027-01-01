#!/usr/bin/env python3
"""The images AWS runs: how each is named, built and checked.

docker-bake.json at the repository root defines every build. An image's tag is the hash of what it is made of, so a tag
the registry holds is an image already built and checked, and an apply knows every image's name from its checkout alone.

    images.py missing             GITHUB_OUTPUT jobs=<the release's builds whose image the registry lacks>
    images.py build <job>         builds what the registry lacks of one job, checks it with no network, pushes it
    images.py check <file.json> [walk]
                                  builds and checks the images of a walk (WALKS), or every image this machine can, pushes
                                  nothing; the file names them
    images.py walks               GITHUB_OUTPUT walks=<the walks these images have not passed>, and as=<the name each
                                  that passes is kept under>
    images.py mirrors             copies the images we do not build into the registry, by their pinned digest
    images.py static              puts the static files of the web's image where windows of older releases find them
    images.py bases               the public images ours are built from and the ones AWS runs as they are, one
                                  `name platform reference` a line
"""

from __future__ import annotations

import argparse
import functools
import hashlib
import io
import json
import os
import pathlib
import platform
import posixpath
import shlex
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from typing import Callable

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import image_checks  # noqa: E402
import inputs  # noqa: E402
import rust_sources  # noqa: E402
from redact import redact  # noqa: E402

ROOT = inputs.ROOT
CONTRACT = json.loads((ROOT / "platforms/foundation-platform/config/aws-platform.contract.json").read_text(encoding="utf-8"))
PINS = json.loads((ROOT / "tools/technology-versions.contract.json").read_text(encoding="utf-8"))["container_images"]
BAKE = json.loads((ROOT / "docker-bake.json").read_text(encoding="utf-8"))
REGISTRY = f"{CONTRACT['account']['id']}.dkr-ecr.{CONTRACT['region']}.on.aws"
PREFIX = CONTRACT["ci"]["images"]["repository_prefix"]
IMAGES = CONTRACT["ci"]["images"]["repositories"]
BUILDKIT = "moby/buildkit:v0.33.0@sha256:6c2fa84a6b61ccd72899dde4239f8d5717f05f9a8ca6f3cad185fb1a95a94de3"

# AWS runs on Graviton, but the RAON agent's vendor ships it for x86 alone. Nothing is emulated.
ON_X86 = {"raon"}
# A registry that stopped answering held a release for 37 minutes. The job run again builds only what is still lacking.
PUSH_SECONDS = 1200
# The services' own images, one program each: built at fixed file times, the same program on the same base is the same
# digest whatever else the release changed. Their tasks name them by it (`digests`), so a service is started again only
# when its own image is another.
SERVICES = [name for name in IMAGES if "SOURCE_DATE_EPOCH" in BAKE["target"][name].get("args", {})]
# The tasks' OpenTofu variable -> its image.
VARIABLES = {"dagster_service_image": "dagster", "dagster_image": "code-location", **{
    f"{name.replace('-', '_')}_image": name for name in IMAGES if name not in ("dagster", "code-location", *SERVICES)}}

# What goes through the images before they are deployed (e2e/run.sh), each on a machine of its own: what members and staff
# do, and the lanes. An image no walk runs is built and checked beside the lanes.
MEMBERS = ["runtime", "code-location", "member-api", "listing-api", "identity", "identity-config", "console", "gongzzang-web"]
WALKS = {"members": MEMBERS, "lanes": ["runtime", "code-location", *(name for name in IMAGES if name not in MEMBERS and name not in ON_X86)]}
# What a walk reads of the checkout besides its images, and what of it is the other walk's alone.
WALK_READS = {"e2e", ".github/actions/release-flow", "scripts/deploy", "scripts/ci/docker-pull.sh", "scripts/ci/lakekeeper-canary.py",
              "tools/technology-versions.contract.json", "packages/web-session/session.sql", "products/gongzzang/apps/web/db",
              "platforms/foundation-platform/config", "platforms/foundation-platform/infra/compose", "platforms/foundation-platform/infra/aws-base/*.sql",
              "platforms/foundation-platform/infra/aws/*.sql", "platforms/foundation-platform/infra/aws/identity.tf",
              "platforms/foundation-platform/infra/aws/edge-probe", "platforms/foundation-platform/infra/aws-lakekeeper",
              "platforms/identity-platform/config", "platforms/identity-platform/infra"}
ANOTHERS = {"members": inputs.glob_pattern("e2e/lanes/**"), "lanes": inputs.glob_pattern("e2e/*.ts")}

EXTENSIONS = "platforms/foundation-platform/contracts/lakehouse/duckdb-extensions.contract.json"
AGENT = "platforms/foundation-platform/config/provider-agent-packages.contract.json"
# What a build takes besides its context: the directories fetched below, by the pins that say what is in them. The compiler
# cache changes no image.
FETCHED = {".build/extensions": {EXTENSIONS}, ".build/cosign": {"tools/cosign.env", "tools/pinned-artifacts.json"}, ".build/sccache": set()}

# The folder each Rust build starts from -> the packages it builds: the files those are built from, laid out below.
LAID_OUT = {build["contexts"]["foundation-source:local"]: build["args"]["PACKAGES"].split() for build in BAKE["target"].values()
            if "PACKAGES" in build.get("args", {})}

# --- names ----------------------------------------------------------------------------------------------


def jobs() -> dict[str, list[str]]:
    """The release's build jobs: a group of the Bake file shares what it is built on, any other image has its own."""
    grouped = {name: group["targets"] for name, group in BAKE["group"].items()}
    return grouped | {name: [name] for name in IMAGES if name not in {each for names in grouped.values() for each in names}}


def under(target: str) -> list[str]:
    """`target` and every target it is built on."""
    contexts = BAKE["target"][target].get("contexts", {}).values()
    return [target, *(each for context in contexts if context.startswith("target:") for each in under(context.removeprefix("target:")))]


def sources(target: str) -> tuple[set[str], set[str]]:
    """The repository paths and globs one target reads: what its Dockerfile copies from the context, never another
    stage's or image's files; and beside those the Dockerfile, what says which files the context leaves out, and the
    pins it fetches by. What a Rust build starts from counts as copied."""
    build = BAKE["target"][target]
    context, dockerfile = build["context"], posixpath.join(build["context"], build.get("dockerfile", "Dockerfile"))
    copied, found = set(), {dockerfile, f"{dockerfile}.dockerignore", posixpath.normpath(f"{context}/.dockerignore")}
    for line in (ROOT / dockerfile).read_text(encoding="utf-8").replace("\\\n", " ").splitlines():
        words = line.split()
        if words and words[0].upper() in ("COPY", "ADD") and not any(word.startswith("--from=") for word in words):
            copied |= {posixpath.normpath(f"{context}/{word}") for word in words[1:-1] if not word.startswith("--") and "://" not in word}
    for each in build.get("contexts", {}).values():
        found |= FETCHED.get(each, set())
        copied |= rust_sources.read_by(LAID_OUT[each]) if each in LAID_OUT else set()
    return copied, found | ({AGENT} if target == "raon" else set())


def left_out(target: str) -> Callable[[str], bool]:
    """Whether Docker leaves a file out of the target's context: the last line of its .dockerignore that names the file
    or a folder above it says (https://docs.docker.com/build/concepts/context/#dockerignore-files)."""
    build = BAKE["target"][target]
    context, own = build["context"], ROOT / build["context"] / f"{build.get('dockerfile', 'Dockerfile')}.dockerignore"
    ignore = own if own.is_file() else ROOT / context / ".dockerignore"
    lines = ignore.read_text(encoding="utf-8").splitlines() if ignore.is_file() else []
    rules = [(not line.startswith("!"), inputs.glob_pattern(line.removeprefix("!"))) for line in reversed(lines) if line and line[0] != "#"]

    def says(path: str) -> bool:
        file = pathlib.PurePosixPath(path).relative_to(context)
        names = [str(file), *map(str, file.parents)][:-1]
        return next((out for out, pattern in rules if any(map(pattern.match, names))), False)

    return says


@functools.cache
def made_of(target: str) -> list:
    copied, beside = sources(target)
    return [BAKE["target"][target], inputs.files_digest(beside), inputs.files_digest(copied, left_out(target))]


def tag(image: str) -> str:
    made = {target: made_of(target) for target in under(image)}
    return hashlib.sha256(json.dumps(made, sort_keys=True).encode()).hexdigest()[:20]


def reference(image: str) -> str:
    return f"{REGISTRY}/{PREFIX}{image}:{tag(image)}"


def variables() -> dict[str, str]:
    return {variable: reference(image) for variable, image in VARIABLES.items()}


# --- the walks ------------------------------------------------------------------------------------------


def walked_as(walk: str) -> str:
    """The name a pass of `walk` is kept under: of the same images by the same steps, whichever commit went through."""
    read = inputs.files_digest(WALK_READS, lambda path: bool(ANOTHERS[walk].match(path)))
    made = json.dumps([{name: tag(name) for name in WALKS[walk]}, read], sort_keys=True)
    return f"walked-{walk}-{hashlib.sha256(made.encode()).hexdigest()[:20]}"


def walked(walk: str) -> bool:
    """Whether a run of this repository's own branches kept a pass under that name. A fork's run keeps its files here
    too, and no answer is not a pass."""
    asked = subprocess.run(["gh", "api", f"repos/{{owner}}/{{repo}}/actions/artifacts?name={walked_as(walk)}&per_page=100"],
                           cwd=ROOT, capture_output=True, text=True, check=False)
    if asked.returncode:
        print(f"images: GitHub did not say whether {walk} passed: {redact(asked.stderr).strip()[-400:]}", file=sys.stderr)
        return False
    return any(not each["expired"] and each["workflow_run"]["head_repository_id"] == each["workflow_run"]["repository_id"]
               for each in json.loads(asked.stdout)["artifacts"])


def walks() -> None:
    left = [walk for walk in WALKS if not walked(walk)]
    for walk in WALKS:
        print(f"images: {walked_as(walk)} {'to walk' if walk in left else 'has passed'}")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write(f"walks={json.dumps(left)}\nas={json.dumps({walk: walked_as(walk) for walk in WALKS})}\n")


# --- the registry ---------------------------------------------------------------------------------------


def run(*command: str, **options) -> subprocess.CompletedProcess:
    return subprocess.run(command, cwd=ROOT, check=True, **options)


def held(repository: str, image_id: str) -> str | None:
    """The digest of the image the registry holds under imageTag=<tag> or imageDigest=<digest>; None when it holds none."""
    asked = subprocess.run(["aws", "ecr", "describe-images", "--region", CONTRACT["region"], "--repository-name", PREFIX + repository,
                            "--image-ids", image_id, "--query", "imageDetails[0].imageDigest", "--output", "text"], capture_output=True, text=True, check=False)
    if asked.returncode and "ImageNotFoundException" not in asked.stderr:
        raise SystemExit(f"FAIL images: ECR did not answer for {repository} {image_id}: {redact(asked.stderr).strip()[-400:]}")
    return None if asked.returncode else asked.stdout.strip()


def lacking(names: list[str]) -> list[str]:
    return [name for name in names if not held(name, f"imageTag={tag(name)}")]


def digests() -> dict[str, str]:
    """The services' own images as their tasks name them. One the registry does not hold is named by its tag: a branch's
    plan shows it, and no apply gets that far (aws-stack.py)."""
    found = {name: held(name, f"imageTag={tag(name)}") for name in SERVICES}
    return {name: f"{REGISTRY}/{PREFIX}{name}@{digest}" if digest else reference(name) for name, digest in found.items()}


def sign_in() -> None:
    password = run("aws", "ecr", "get-login-password", "--region", CONTRACT["region"], capture_output=True).stdout
    run("docker", "login", "--username", "AWS", "--password-stdin", REGISTRY, input=password)


def mirrors() -> None:
    repository = CONTRACT["ci"]["images"]["mirrors_repository"]
    for name in CONTRACT["images"]["mirrors"]:
        if held(repository, f"imageDigest={PINS[name]}"):
            continue
        image, _, version = name.rpartition(":")
        # One source and nothing added: the index goes over byte for byte, so its digest is still the pin.
        run("docker", "buildx", "imagetools", "create", "--tag", f"{REGISTRY}/{PREFIX}{repository}:{image.replace('/', '-')}-{version}",
            f"{image}@{PINS[name]}", timeout=PUSH_SECONDS)
        if not held(repository, f"imageDigest={PINS[name]}"):
            raise SystemExit(f"FAIL images: the copy of {name} is not {PINS[name]}")
        print(f"images: copied {name}", flush=True)


def bases() -> list[str]:
    """The pins a build of ours names, and the mirrored ones: what a raise of a pin changes in what AWS runs."""
    dockerfiles = "".join((ROOT / build["context"] / build.get("dockerfile", "Dockerfile")).read_text(encoding="utf-8")
                          for build in BAKE["target"].values())
    return [name for name, digest in PINS.items() if name in CONTRACT["images"]["mirrors"] or f"{name}@{digest}" in dockerfiles]


# --- the web's static files -----------------------------------------------------------------------------

WEB = "gongzzang-web"
# Where its image has them (products/gongzzang/apps/web/Dockerfile).
STATIC = "/app/products/gongzzang/apps/web/.next/static"
# The script and style files say their characters are UTF-8; the AWS CLI names the others by their extension.
TEXT = {"*.js": "text/javascript; charset=utf-8", "*.css": "text/css; charset=utf-8"}


def static_layer(image: dict, manifest: dict) -> str:
    """The digest of the one layer the files came in: the history names what made each layer, in the layers' order."""
    made = [each["created_by"] for each in image["history"] if not each.get("empty_layer")]
    [at] = [index for index, by in enumerate(made) if by.startswith("COPY ") and f" {STATIC} " in by]
    return manifest["layers"][at]["digest"]


def copies(directory: pathlib.Path, target: str) -> list[list[str]]:
    """The AWS CLI calls that put every file of `directory` but a source map at `target`, each written anew. A file's
    name is its content's, as Next itself answers it."""
    whole = ["aws", "s3", "cp", str(directory), target, "--recursive", "--only-show-errors", "--cache-control", "public, max-age=31536000, immutable"]
    rest = [word for pattern in ("*.map", *TEXT) for word in ("--exclude", pattern)]
    return [[*whole, *rest]] + [[*whole, "--exclude", "*", "--include", pattern, "--content-type", kind] for pattern, kind in TEXT.items()]


def static() -> None:
    """Every release puts its web's files again, built in it or not, so they outlive the store's days for as long as that
    web runs. Only their layer is fetched, 2 MB of the image's 101: what leaves the registry is paid for."""
    image, manifest = (json.loads(run("docker", "buildx", "imagetools", "inspect", *how, reference(WEB), capture_output=True).stdout)
                       for how in (("--format", "{{json .Image}}"), ("--raw",)))
    digest = static_layer(image, manifest)
    asked = run("aws", "ecr", "get-download-url-for-layer", "--region", CONTRACT["region"], "--repository-name", PREFIX + WEB,
                "--layer-digest", digest, capture_output=True)
    with urllib.request.urlopen(json.loads(asked.stdout)["downloadUrl"], timeout=60) as answer:
        layer = answer.read()
    if f"sha256:{hashlib.sha256(layer).hexdigest()}" != digest:
        raise SystemExit(f"FAIL images: the registry's layer {digest} is not what its name says")
    kept = CONTRACT["gongzzang_app"]["kept_static"]
    with tempfile.TemporaryDirectory() as folder, tarfile.open(fileobj=io.BytesIO(layer)) as files:
        files.extractall(folder, filter="data")
        directory = pathlib.Path(folder, STATIC.lstrip("/"))
        for command in copies(directory, f"s3://{kept['bucket']}/{kept['prefix']}"):
            run(*command)
        print(f"images: kept {sum(each.is_file() for each in directory.rglob('*'))} static files of {reference(WEB)}")


# --- builds ---------------------------------------------------------------------------------------------


def fetch(targets: list[str]) -> None:
    """The directories the targets take as contexts: each Rust build's files, and what the one pinned fetcher fills."""
    taken = {context: target for target in targets for context in BAKE["target"][target].get("contexts", {}).values()}
    for context in sorted(taken.keys() & LAID_OUT.keys()):
        rust_sources.lay_out(LAID_OUT[context], ROOT / context, left_out(taken[context]))
    pinned = [sys.executable, "-I", "-B", "scripts/ci/fetch_pinned.py"]
    for context in sorted({each for target in targets for each in BAKE["target"][target].get("contexts", {}).values() if each in FETCHED}):
        out = ROOT / context
        out.mkdir(parents=True, exist_ok=True)
        if context == ".build/extensions":
            contract = json.loads((ROOT / EXTENSIONS).read_text(encoding="utf-8"))
            for name in contract["load_order"]:
                file = contract["distributions"][name]["platforms"][f"linux-{platform.machine()}"]["file"]["name"]
                run(*pinned, "distribution", EXTENSIONS, name, "--output", str(out / file))
        elif context == ".build/cosign":
            run(*pinned, "tool", "cosign", "--output", str(out / "cosign"))
        else:
            archive = out.parent / "sccache.tar.gz"
            run(*pinned, "tool", "sccache", "--output", str(archive))
            with tarfile.open(archive) as tar:
                [member] = [each for each in tar.getmembers() if each.isfile() and each.name.endswith("/sccache")]
                member.name = "sccache"
                tar.extract(member, out, filter="data")


def store() -> dict[str, str] | None:
    """CI's cache bucket on R2 (tools/sccache.env), when this job holds a key pair of it. Main's environment alone holds
    the pair that writes, so what a build takes from it only main made."""
    names = ("SCCACHE_R2_ENDPOINT", "CI_SCCACHE_ACCESS_KEY_ID", "CI_SCCACHE_SECRET_ACCESS_KEY")
    if not all(os.environ.get(name) for name in names):
        return None
    pins = dict(line.split("=", 1) for line in (ROOT / "tools/sccache.env").read_text(encoding="utf-8").splitlines() if line and not line.startswith("#"))
    return dict(zip(("endpoint", "id", "secret"), (os.environ[name] for name in names), strict=True)) | {"bucket": pins["SCCACHE_BUCKET"], "prefix": pins["SCCACHE_KEY_PREFIX"]}


def build_environment(cache: dict[str, str] | None, push: bool) -> dict[str, str]:
    """What Bake reads: the agent package's pin, the compiler cache's settings as the secret the Dockerfiles source, and
    the key pair, which BuildKit's S3 cache takes by these names."""
    agent = json.loads((ROOT / AGENT).read_text(encoding="utf-8"))["packages"]["raonk-2018"]
    environment = os.environ | {"RAON_DEB_URL": agent["url"], "RAON_DEB_SHA256": agent["sha256"], "PERFECTORY_SCCACHE_SETTINGS": ""}
    if cache:
        settings = {"SCCACHE_BUCKET": cache["bucket"], "SCCACHE_REGION": "auto", "SCCACHE_S3_KEY_PREFIX": f"{cache['prefix']}/release",
                    "SCCACHE_ENDPOINT": cache["endpoint"], "SCCACHE_S3_RW_MODE": "READ_WRITE" if push else "READ_ONLY",
                    "AWS_ACCESS_KEY_ID": cache["id"], "AWS_SECRET_ACCESS_KEY": cache["secret"], "RUSTC_WRAPPER": "/opt/sccache/sccache"}
        environment |= {"AWS_ACCESS_KEY_ID": cache["id"], "AWS_SECRET_ACCESS_KEY": cache["secret"],
                        "PERFECTORY_SCCACHE_SETTINGS": "".join(f"export {name}={shlex.quote(value)}\n" for name, value in settings.items())}
        environment.pop("AWS_SESSION_TOKEN", None)
    return environment


def layers(cache: dict[str, str] | None, targets: list[str], write: bool) -> list[str]:
    """Every stage's layers, kept in the cache bucket under the target's name. A cache that cannot be read or written costs
    a longer build, nothing else."""
    if not cache:
        return []
    place = f"type=s3,region=auto,use_path_style=true,bucket={cache['bucket']},endpoint_url={cache['endpoint']},prefix={cache['prefix']}/layers/"
    named = {target: f"{place},name={target}-{platform.machine()}" for target in targets}
    return [option for target, at in named.items() for option in (
        "--set", f"{target}.cache-from={at}", *(("--set", f"{target}.cache-to={at},mode=max,ignore-error=true") if write else ()))]


def build(names: list[str], push: bool) -> dict[str, str]:
    """Builds `names` together, loads and checks each, and pushes it under its tag. Returns name -> the loaded image."""
    targets = sorted({each for name in names for each in under(name)})
    fetch(targets)
    cache = store()
    environment = build_environment(cache, push)
    loaded = {name: f"perfectory/{name}:built" for name in names}

    def bake(tags: dict[str, str], *options: str, seconds: int | None = None) -> None:
        run("docker", "buildx", "bake", "--builder", "images", "--file", "docker-bake.json", "--provenance=false", "--sbom=false",
            *(option for name, each in tags.items() for option in ("--set", f"{name}.tags={each}")), *options, *names, env=environment, timeout=seconds)

    bake(loaded, "--load", *layers(cache, targets, write=False))
    for name in names:
        image_checks.CHECKS[name](loaded[name])
        print(f"images: {name} passes its check", flush=True)
    if push:
        bake({name: reference(name) for name in names}, "--push", *layers(cache, targets, write=True), seconds=PUSH_SECONDS)
    return loaded


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("missing")
    sub.add_parser("mirrors")
    sub.add_parser("static")
    sub.add_parser("bases")
    sub.add_parser("build").add_argument("job", choices=sorted(jobs()))
    sub.add_parser("walks")
    check = sub.add_parser("check")
    check.add_argument("out", type=pathlib.Path)
    check.add_argument("walk", nargs="?", choices=sorted(WALKS))
    arguments = parser.parse_args()
    if arguments.command == "missing":
        found = {job: lacking(names) for job, names in jobs().items()}
        for name in IMAGES:
            print(f"images: {name} {tag(name)} {'to build' if any(name in names for names in found.values()) else 'is there'}")
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
            output.write("jobs=" + json.dumps([{"job": job, "x86": job in ON_X86}
                                               for job, names in found.items() if names]) + "\n")
        return 0
    if arguments.command == "walks":
        walks()
        return 0
    if arguments.command == "mirrors":
        sign_in()
        mirrors()
        return 0
    if arguments.command == "static":
        sign_in()
        static()
        return 0
    if arguments.command == "bases":
        for name in bases():
            print(name, "linux/arm64", f"{name.rpartition(':')[0]}@{PINS[name]}")
        return 0
    run("docker", "buildx", "create", "--name", "images", "--driver", "docker-container", "--driver-opt", f"image={BUILDKIT}")
    if arguments.command == "build":
        sign_in()
        names = lacking(jobs()[arguments.job])
        if names:
            build(names, push=True)
        return 0
    # One job after another: the release's machines each build one, and two Rust links at once do not fit this one.
    images = {}
    wanted = WALKS.get(arguments.walk, IMAGES)
    for job, grouped in jobs().items():
        names = [name for name in grouped if name in wanted]
        if names and (job in ON_X86) == (platform.machine() == "x86_64"):
            images |= build(names, push=False)
    arguments.out.write_text(json.dumps(images, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""The AWS images' record of one commit: what foundation-release-build.yml's aws-record
job runs once the release job and the arm64 build (scripts/deploy/aws-images-build.py) are both done. It downloads
nothing and builds nothing: a job that runs only this needs no pinned cache, only skopeo and docker, on either runner.

`--join` reads <out>/built.json, which the aws-images job wrote and handed over as its output: the release's amd64
publisher is joined with the arm64 one into <commit>-aws-publisher (unless the publisher was taken from an earlier
release), and the record and subjects.sha256 are written, which name every image this commit signs and the record.
After the attestation, `--publish-record` puts the record up as <commit>-aws-images (config/aws-platform.contract.json
images.record_tag): the one input an apply reads (scripts/deploy/aws-release-images.py).

    <out>/subjects.sha256    sha256 and name of each image this commit signs and of aws-images.json
    <out>/aws-images.json    foundation-platform.aws_images.v1: each image's tag, digest and platforms
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PLATFORM_TREE = ROOT / "platforms" / "foundation-platform"
AWS_CONTRACT = PLATFORM_TREE / "config" / "aws-platform.contract.json"
TARGET = "linux/arm64"
DIGEST = re.compile(r"sha256:[0-9a-f]{64}")
SCHEMA = "foundation-platform.aws_images.v1"
RECORD = "aws-images.json"
BUILT = "built.json"


def run(*args: str, capture: bool = False) -> str:
    result = subprocess.run(list(args), cwd=PLATFORM_TREE, check=True, text=True,
                            stdout=subprocess.PIPE if capture else None)
    return result.stdout if capture else ""


def images_contract() -> dict:
    """Where AWS takes its images from: the repository and the record's tag (aws-platform.contract.json)."""
    return json.loads(AWS_CONTRACT.read_text(encoding="utf-8"))["images"]


def record_tag(commit: str) -> str:
    return images_contract()["record_tag"].replace("<commit>", commit)


def manifest_image():
    spec = importlib.util.spec_from_file_location("release_manifest_image", ROOT / "scripts/ci/release-manifest-image.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# GHCR answers a read of a manifest it has just taken with "manifest unknown" for a while, and skopeo's --retry-times
# does not retry that answer: the read waits after each of the release contract's delays, as release-push.sh's does
# (tools/release-build.contract.json registry.read_delays_seconds and its reason; RELEASE_PUSH_READ_DELAYS overrides
# them for a self-test).
RELEASE_CONTRACT = ROOT / "tools" / "release-build.contract.json"
READ_DELAYS = tuple(int(each) for each in os.environ["RELEASE_PUSH_READ_DELAYS"].split()) if "RELEASE_PUSH_READ_DELAYS" in os.environ else \
    tuple(json.loads(RELEASE_CONTRACT.read_text(encoding="utf-8"))["registry"]["read_delays_seconds"])


def readable(reference: str, digest: str) -> bool:
    """The raw manifest the registry serves at `reference` hashes to `digest`, read again after each delay."""
    for delay in (0, *READ_DELAYS):
        time.sleep(delay)
        found = subprocess.run(["skopeo", "inspect", "--raw", f"docker://{reference}"], cwd=PLATFORM_TREE, capture_output=True, check=False)
        if found.returncode == 0 and "sha256:" + hashlib.sha256(found.stdout).hexdigest() == digest:
            return True
    return False


def push(layout: Path, name: str, digest: str, reference: str) -> None:
    """One manifest of the layout, byte for byte: the push's own answer (--digestfile) is the first check, then the
    registry is read back by that digest (release-push.sh's two checks)."""
    with tempfile.TemporaryDirectory(prefix="aws-images-push-") as temporary:
        answer = Path(temporary) / "pushed"
        run("skopeo", "copy", "--command-timeout", "10m", "--quiet", "--retry-times", "3", "--preserve-digests", "--digestfile", str(answer),
            f"oci:{layout}:{name}", f"docker://{reference}")
        pushed = answer.read_text(encoding="utf-8").strip()
    if pushed != digest:
        raise SystemExit(f"FAIL aws-images: {reference} went up as {pushed}, not {digest}")
    if not readable(f"{reference.rsplit(':', 1)[0]}@{digest}", digest):
        raise SystemExit(f"FAIL aws-images: {reference} is not readable as {digest} after {sum(READ_DELAYS)}s")


def tag_index(reference: str, *sources: str) -> str:
    """Tags `reference` with an index over `sources` and returns its digest, hashed from the bytes imagetools pushes
    (--dry-run prints them: buildx commands/imagetools/create.go), so nothing is read back by tag right after the push,
    which GHCR may answer with manifest unknown (registry.read_delays_reason); the push is then read back by digest."""
    command = ["docker", "buildx", "imagetools", "create", "--tag", reference, *sources]
    index = subprocess.run([*command[:4], "--dry-run", *command[4:]], cwd=PLATFORM_TREE, check=True,
                           capture_output=True).stdout.removesuffix(b"\n")
    digest = "sha256:" + hashlib.sha256(index).hexdigest()
    run(*command)
    if not readable(f"{reference.rsplit(':', 1)[0]}@{digest}", digest):
        raise SystemExit(f"FAIL aws-images: {reference} is not readable as {digest} after {sum(READ_DELAYS)}s")
    return digest


def join(out: Path, repository: str, release_publisher: str | None, raon_image: str | None = None) -> int:
    """The record of what the aws-images job built (<out>/built.json): the release's amd64 publisher joined with this
    commit's arm64 one into <commit>-aws-publisher (unless the publisher was taken from an earlier release), the RAON
    archives' linux/amd64 task image the aws-raon job pushed (`raon_image`) as <commit>-aws-raon, and subjects.sha256
    over every image this commit signs and the record."""
    built = json.loads((out / BUILT).read_text(encoding="utf-8"))
    commit = run("git", "rev-parse", "HEAD", capture=True).strip()
    if built.get("schema_version") != SCHEMA or built.get("source_commit") != commit:
        raise SystemExit(f"FAIL aws-images: {out / BUILT} is not what the aws-images job built for {commit}")
    publisher = built["publisher"]
    if "tag" not in publisher:
        if not DIGEST.fullmatch(release_publisher or "") or not DIGEST.fullmatch(publisher.get(TARGET, "")):
            raise SystemExit("FAIL aws-images: joining the publisher takes the release's amd64 and the arm64 digest")
        joined = f"{repository}:{commit}-aws-publisher"
        publisher = {"tag": joined, "digest": tag_index(joined, f"{repository}@{release_publisher}",
                                                        f"{repository}@{publisher[TARGET]}"), "platforms": ["linux/amd64", TARGET],
                     "linux/amd64": release_publisher, TARGET: publisher[TARGET]}
    images = {"publisher": publisher, **built["images"]}
    if raon_image is not None:
        if not DIGEST.fullmatch(raon_image):
            raise SystemExit("FAIL aws-images: --raon-image is not a sha256 digest")
        raon = f"{repository}:{commit}-aws-raon"
        images["raon"] = {"tag": raon, "digest": tag_index(raon, f"{repository}@{raon_image}"), "platforms": ["linux/amd64"],
                          "linux/amd64": raon_image}
    record = {"schema_version": SCHEMA, "source_commit": commit, "images": images, "measured": built["measured"]}
    (out / RECORD).write_text(json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    # The images and the record that names them, under one attestation: an apply verifies the record, then each digest
    # in it against the commit it names (this one, or the earlier release a taken image was signed for).
    (out / "subjects.sha256").write_text("".join(
        f"{image['digest'].split(':')[1]}  {image['tag']}\n" for image in record["images"].values()
        if image.get("source_commit", commit) == commit)
        + f"{hashlib.sha256((out / RECORD).read_bytes()).hexdigest()}  {RECORD}\n", encoding="utf-8")
    print(json.dumps({name: image["digest"] for name, image in record["images"].items()}, sort_keys=True))
    return 0


def publish_record(out: Path, repository: str) -> int:
    """The attested record as one small image, <commit>-aws-images, read back by digest. A rerun of the same
    commit replaces it, as it replaces that commit's image tags; every record an apply reads is attested."""
    record = json.loads((out / RECORD).read_text(encoding="utf-8"))
    commit = record["source_commit"]
    if record.get("schema_version") != SCHEMA or not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise SystemExit(f"FAIL aws-images: {out / RECORD} is not a {SCHEMA} record of one commit")
    with tempfile.TemporaryDirectory(prefix="aws-images-record-") as temporary:
        layout = Path(temporary) / "layout"
        digest = manifest_image().write_image(out, layout, (RECORD,), "aws-images")
        push(layout, "aws-images", digest, f"{repository}:{record_tag(commit)}")
    print(f"aws-images: {repository}:{record_tag(commit)} {digest}", flush=True)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--repository", required=True, help="ghcr.io/<owner>/<release package>")
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--join", action="store_true",
                        help="join the release's amd64 publisher with <out>/built.json's arm64 one and write the record")
    action.add_argument("--publish-record", action="store_true",
                        help="publish <out>/aws-images.json as the commit's record, once the job has attested it")
    parser.add_argument("--release-publisher",
                        help="with --join: the release's linux/amd64 publisher manifest digest (the release job's output)")
    parser.add_argument("--raon-image",
                        help="with --join: the RAON task image's linux/amd64 manifest digest (the aws-raon job's output)")
    arguments = parser.parse_args()
    if arguments.repository != images_contract()["repository"]:
        raise SystemExit(f"FAIL aws-images: {arguments.repository} is not the contract's images.repository")
    if arguments.publish_record:
        return publish_record(arguments.out, arguments.repository)
    return join(arguments.out, arguments.repository, arguments.release_publisher, arguments.raon_image)


if __name__ == "__main__":
    sys.exit(main())

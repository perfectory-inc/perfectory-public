#!/usr/bin/env python3
"""The AWS images of one release commit, verified, as OpenTofu's variables.

    aws-release-images.py <commit> --out <file.tfvars.json> [--runtime-commit <commit>]
    aws-release-images.py --newest   the images AWS runs, one `name platform reference` a line: the newest release's
                                     of HEAD's history and the mirrored ones; read only, nothing verified

An apply takes one commit. Its record, <commit>-aws-images in the release package (written, attested and
published by the release workflow's aws-images job), names every image of that commit by digest. This:

1. reads the record from the registry, anonymously (the package is public);
2. verifies the record, then every image it names, with `gh attestation verify`: signed by the contract's
   workflow of the contract's repository, from the contract's ref, built from that very commit
   (`--source-digest`), on a GitHub-hosted runner. An image the record says an earlier commit built (the
   Dagster image, built only when its inputs change) is verified against that commit. Any check that does
   not pass stops it;
3. writes `dagster_service_image` (the webserver and the daemon), `dagster_image` (the code location's code
   server and its runs), `maintenance_image` (the maintenance location's) and `runtime_image`
   (the migrator) by digest.

`--runtime-commit`: the runtime image from another release, verified the same way. A rollback moves the
code location back and keeps the newer runtime: migrations only go forward.
Nothing here reads a secret; `gh` needs the applier's GitHub login to read attestations.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import re
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / "platforms" / "foundation-platform" / "config" / "aws-platform.contract.json"
SCHEMA = "foundation-platform.aws_images.v1"
RECORD = "aws-images.json"
COMMIT = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"sha256:[0-9a-f]{64}")
# The record's image whose digest each variable takes.
VARIABLES = {"dagster_service_image": "dagster", "dagster_image": "code-location", "maintenance_image": "maintenance",
             "runtime_image": "runtime", "raon_image": "raon", "console_image": "console", "identity_image": "identity",
             "tiles_image": "tiles", "documents_image": "documents", "matching_image": "matching",
             "gongzzang_web_image": "gongzzang-web", "identity_config_image": "identity-config"}
# Images a record of an older release does not name: the variable is null there (the stack then defines nothing
# that runs it), never an error. maintenance: first built by the release that added it; raon: the RAON
# archives' x86 task, likewise; console and identity: the staff console and the
# identity runtime for the services that leave the data host (W130), likewise; tiles: the map tile bakes' task (W135),
# likewise; documents: the task that reads the complexes' notices, likewise; matching: the masked-lot training task, likewise; gongzzang-web:
# Gongzzang's task (owner decision 8, infra/aws gongzzang.tf), likewise; identity-config: the identity configuration's
# runner (infra/identity-zitadel/Dockerfile), likewise.
LATER_IMAGES = {"maintenance", "raon", "console", "identity", "tiles", "documents", "matching", "gongzzang-web",
                "identity-config"}


def images_contract() -> dict:
    return json.loads(CONTRACT.read_text(encoding="utf-8"))["images"]


def registry_get(images: dict, path: str, accept: str) -> bytes:
    """GET <registry>/v2/<package>/<path> with an anonymous pull token."""
    host, package = images["repository"].split("/", 1)
    scope = urllib.parse.quote(f"repository:{package}:pull", safe=":/")
    with urllib.request.urlopen(f"https://{host}/token?scope={scope}", timeout=30) as response:
        token = json.load(response)["token"]
    request = urllib.request.Request(f"https://{host}/v2/{package}/{path}",
                                     headers={"Authorization": f"Bearer {token}", "Accept": accept})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def read_record(images: dict, commit: str, directory: Path) -> Path:
    """The commit's record, written to `directory`, its layer checked against the digest its manifest names."""
    tag = images["record_tag"].replace("<commit>", commit)
    manifest = json.loads(registry_get(images, f"manifests/{tag}", "application/vnd.oci.image.manifest.v1+json"))
    [layer] = manifest["layers"]
    data = registry_get(images, f"blobs/{layer['digest']}", "application/octet-stream")
    if "sha256:" + hashlib.sha256(data).hexdigest() != layer["digest"]:
        raise SystemExit(f"FAIL aws-release-images: the layer of {tag} is not the bytes its manifest names")
    with tarfile.open(fileobj=io.BytesIO(gzip.decompress(data))) as archive:
        member = archive.extractfile(RECORD)
        if member is None:
            raise SystemExit(f"FAIL aws-release-images: {tag} holds no {RECORD}")
        path = directory / commit / RECORD
        path.parent.mkdir(parents=True)
        path.write_bytes(member.read())
    return path


def verify(images: dict, commit: str, target: str) -> None:
    """`gh attestation verify` for one target (a file, or oci://<image>@<digest>); exits on anything but a pass."""
    repository = images["source_repository"]
    result = subprocess.run(
        ["gh", "attestation", "verify", target, "--repo", repository,
         "--signer-workflow", f"{repository}/{images['signer_workflow']}", "--source-ref", images["source_ref"],
         "--source-digest", commit, "--deny-self-hosted-runners"],
        capture_output=True, text=True, encoding="utf-8", check=False)
    if result.returncode != 0:
        raise SystemExit(f"FAIL aws-release-images: {target} is not attested by {images['signer_workflow']} of "
                         f"{repository} at {images['source_ref']} for {commit}:\n{redact(result.stderr or result.stdout).strip()[-800:]}")
    print(f"aws-release-images: verified {target}", flush=True)


def verified_digests(images: dict, commit: str, directory: Path, only: set[str] | None = None) -> dict[str, str]:
    """{image name: digest} of the commit's record (of `only`, when given), after the record and each digest passed `verify`."""
    path = read_record(images, commit, directory)
    verify(images, commit, str(path))
    record = json.loads(path.read_text(encoding="utf-8"))
    if record.get("schema_version") != SCHEMA or record.get("source_commit") != commit:
        raise SystemExit(f"FAIL aws-release-images: the record of {commit} is not a {SCHEMA} record of that commit")
    digests = {}
    for name, image in record["images"].items():
        if only is not None and name not in only:
            continue
        if not DIGEST.fullmatch(image.get("digest", "")):
            raise SystemExit(f"FAIL aws-release-images: {name} in the record of {commit} has no sha256 digest")
        source = image.get("source_commit", commit)
        if not COMMIT.fullmatch(source):
            raise SystemExit(f"FAIL aws-release-images: {name} in the record of {commit} names no source commit")
        verify(images, source, f"oci://{images['repository']}@{image['digest']}")
        digests[name] = image["digest"]
    return digests


def newest(images: dict) -> list[tuple[str, str, str]]:
    """(name, platform, reference by digest) of each image of the newest release of HEAD's history, then each mirror."""
    commits = subprocess.run(["git", "log", "--format=%H"], cwd=ROOT, capture_output=True, text=True, check=True)
    for commit in commits.stdout.split():
        with tempfile.TemporaryDirectory(prefix="aws-release-images-") as temporary:
            try:
                record = json.loads(read_record(images, commit, Path(temporary)).read_text(encoding="utf-8"))
            except urllib.error.HTTPError as error:
                if error.code != 404:
                    raise
                continue
        break
    else:
        raise SystemExit("FAIL aws-release-images: no commit of this checkout's history has a release record")
    pins = json.loads((ROOT / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))
    return [(name, platform, f"{images['repository']}@{image['digest']}")
            for name, image in sorted(record["images"].items()) for platform in image["platforms"]] + [
        (name, "linux/arm64", f"{images['repository']}@{pins['container_images'][name]}") for name in images["mirrors"]]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    if sys.argv[1:] == ["--newest"]:
        for image in newest(images_contract()):
            print(*image)
        return 0
    parser.add_argument("commit", help="the release commit to apply (40 hex)")
    parser.add_argument("--out", required=True, type=Path, help="the .tfvars.json file to write")
    parser.add_argument("--runtime-commit", help="the release commit whose runtime image to apply (default: commit)")
    arguments = parser.parse_args()
    runtime_commit = arguments.runtime_commit or arguments.commit
    for value in (arguments.commit, runtime_commit):
        if not COMMIT.fullmatch(value):
            raise SystemExit(f"FAIL aws-release-images: {value} is not a 40-hex commit")
    images = images_contract()
    with tempfile.TemporaryDirectory(prefix="aws-release-images-") as temporary:
        directory = Path(temporary)
        code = verified_digests(images, arguments.commit, directory)
        runtime = code if runtime_commit == arguments.commit else verified_digests(images, runtime_commit, directory)
    chosen = {name: (runtime if name == "runtime_image" else code).get(image) for name, image in VARIABLES.items()}
    missing = [VARIABLES[name] for name, digest in chosen.items() if digest is None and VARIABLES[name] not in LATER_IMAGES]
    if missing:
        raise SystemExit(f"FAIL aws-release-images: the record of {arguments.commit} names no {missing}")
    variables = {name: None if digest is None else f"{images['repository']}@{digest}" for name, digest in chosen.items()}
    arguments.out.write_text(json.dumps(variables, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"aws-release-images: wrote {arguments.out}: code location of {arguments.commit}, runtime of {runtime_commit}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

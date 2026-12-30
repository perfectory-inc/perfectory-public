#!/usr/bin/env python3
"""Copy the static files of the web an apply is about to run into the store a window of an older release reads them from
(config/aws-platform.contract.json gongzzang_app.kept_static).

    keep-web-static.py <commit>

The aws-apply workflow runs it before `aws-stack.py apply platform`, on every run: a release's files are in the store
before its web answers, and the running release's are copied again each day, so they outlive the store's lifecycle for as
long as the release runs. Anything that fails stops the job before the web moves. The image is the release's, attested.
"""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / "platforms" / "foundation-platform" / "config" / "aws-platform.contract.json"
IMAGE = "gongzzang-web"
# Where the image has them (products/gongzzang/apps/web/Dockerfile).
SOURCE = "/app/products/gongzzang/apps/web/.next/static"
# A file's name is its content's, as Next itself answers it.
CACHE = "public, max-age=31536000, immutable"
# The script and style files say their characters are UTF-8; the AWS CLI names the others by their extension.
TEXT = {"*.js": "text/javascript; charset=utf-8", "*.css": "text/css; charset=utf-8"}


def release_images():
    spec = importlib.util.spec_from_file_location("aws_release_images", ROOT / "scripts" / "deploy" / "aws-release-images.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def copies(directory: Path, target: str) -> list[list[str]]:
    """The AWS CLI calls that put every file of `directory` but a source map at `target`, each written anew."""
    whole = ["aws", "s3", "cp", str(directory), target, "--recursive", "--only-show-errors", "--cache-control", CACHE]
    rest = [word for pattern in ("*.map", *TEXT) for word in ("--exclude", pattern)]
    return [[*whole, *rest]] + [[*whole, "--exclude", "*", "--include", pattern, "--content-type", kind] for pattern, kind in TEXT.items()]


def main(argv: list[str]) -> int:
    [commit] = argv
    module = release_images()
    images, store = module.images_contract(), json.loads(CONTRACT.read_text(encoding="utf-8"))["gongzzang_app"]["kept_static"]
    with tempfile.TemporaryDirectory(prefix="keep-web-static-") as temporary:
        work = Path(temporary)
        digest = module.verified_digests(images, commit, work, only={IMAGE})[IMAGE]
        # Never started: its files are read out of it.
        container = subprocess.run(["docker", "create", f"{images['repository']}@{digest}"], check=True, capture_output=True,
                                   text=True).stdout.strip()
        subprocess.run(["docker", "cp", f"{container}:{SOURCE}", str(work / "static")], check=True)
        files = sum(1 for path in (work / "static").rglob("*.js"))
        if not files:
            raise SystemExit(f"FAIL keep-web-static: {SOURCE} of the web's image holds no script file")
        for command in copies(work / "static", f"s3://{store['bucket']}/{store['prefix']}"):
            subprocess.run(command, check=True)
    print(f"keep-web-static: kept the static files of {commit} ({files} scripts)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

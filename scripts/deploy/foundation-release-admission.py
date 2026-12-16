#!/usr/bin/env python3
"""The images a Foundation release builds, and the arguments each is built with (root ADR-0276 §2).

scripts/deploy/foundation-release-build.py and scripts/deploy/aws-images-build.py read them from here, so both build
one definition: each image's Dockerfile and context, its job count from tools/release-build.contract.json, and the
BuildKit image every build runs in.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
BUILD_CONTRACT = REPOSITORY_ROOT / "tools/release-build.contract.json"
BUILDKIT_IMAGE = "moby/buildkit:v0.33.0@sha256:6c2fa84a6b61ccd72899dde4239f8d5717f05f9a8ca6f3cad185fb1a95a94de3"
# (name, Dockerfile, context) of the release's own images, relative to the platform tree.
RELEASE_IMAGES = (
    ("publisher", "services/foundation-outbox-publisher/Dockerfile.lakehouse-control", "."),
    ("tippecanoe", "infra/tiles/tippecanoe/Dockerfile", "infra/tiles/tippecanoe"),
)
# Each image's job count, from the contract, reaches its Dockerfile as the build argument it names.
JOBS_ARGUMENT = {"publisher": ("cargo_build_jobs", "CARGO_BUILD_JOBS"), "tippecanoe": ("make_jobs", "MAKE_JOBS")}


def require_sha(value: str) -> None:
    if not re.fullmatch(r"[0-9a-f]{40}", value):
        raise ValueError("release id must be a lowercase 40-character Git SHA")


def build_args() -> dict[str, dict[str, int]]:
    """Each release image's build arguments: its job count from the build contract (ADR-0137)."""
    try:
        builders = json.loads(BUILD_CONTRACT.read_text(encoding="utf-8"))["builders"]
        args = {}
        for name, (key, argument) in JOBS_ARGUMENT.items():
            jobs = builders[name][key]
            if not isinstance(jobs, int) or isinstance(jobs, bool) or not 1 <= jobs <= 64:
                raise ValueError(f"{name}.{key} must be an integer from 1 to 64")
            args[name] = {argument: jobs}
        return args
    except (OSError, KeyError, TypeError, json.JSONDecodeError) as error:
        raise ValueError(f"release build contract {BUILD_CONTRACT} is unreadable: {error}") from error

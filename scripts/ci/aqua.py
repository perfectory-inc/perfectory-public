#!/usr/bin/env python3
"""Run the pinned aqua against this repository's aqua.yaml (root ADR-0197, its 2026-12-18 aqua addendum).

  aqua.py exec -- <tool> [args]    run a CLI tool aqua.yaml pins; aqua installs it on first use
  aqua.py install [<tool> ...]     install every tool for this platform, or the ones named
  aqua.py which <tool>             the installed executable's path
  aqua.py update-checksum --prune  after a version bump in aqua.yaml (commit aqua-checksums.json)

aqua downloads each tool, refuses one whose SHA-256 aqua-checksums.json does not hold (require_checksum),
and keeps it under AQUA_ROOT_DIR, which CI restores with .github/actions/pinned-cache, so a warm job never
touches the network. This script only brings aqua itself, through the one pinned fetcher (tools/aqua.env),
so a caller needs nothing installed beforehand.
"""

from __future__ import annotations

import os
import pathlib
import subprocess
import sys
from collections.abc import Sequence
from typing import Any

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import fetch_pinned  # noqa: E402

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(fetch_pinned.ROOT / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

ROOT = fetch_pinned.ROOT
CONFIG = ROOT / "aqua.yaml"
POLICY = ROOT / "tools" / "aqua" / "policy.yaml"


def command() -> list[str]:
    """The pinned aqua for this platform, pointed at this repository's configuration."""
    system, machine = fetch_pinned.current_platform()
    pin = fetch_pinned.tool_pin(fetch_pinned.load_registry(), "aqua", system, machine)
    if pin is None:
        raise fetch_pinned.FetchError(f"aqua is not pinned for {system}-{machine}")
    member = "aqua.exe" if system == "windows" else "aqua"
    return [str(fetch_pinned.cached_member(fetch_pinned.fetch(*pin), member)), "-c", str(CONFIG)]


def environment() -> dict[str, str]:
    env = dict(os.environ)
    # The one directory CI caches beside the fetcher's (.github/actions/pinned-cache).
    env.setdefault("AQUA_ROOT_DIR", str(pathlib.Path.home() / ".cache" / "perfectory" / "aqua"))
    # Lets the local registry (tools/aqua/registry.yaml) serve the releases the standard one lacks.
    env["AQUA_POLICY_CONFIG"] = os.pathsep.join(filter(None, (str(POLICY), env.get("AQUA_POLICY_CONFIG"))))
    # The SHA-256 in aqua-checksums.json is the gate, as it was before aqua. GitHub's artifact attestations need
    # a token most jobs do not carry, and aqua >= 2.66.1 then refuses the install instead of skipping the check.
    env["AQUA_DISABLE_GITHUB_ARTIFACT_ATTESTATION"] = "true"
    return env


def run(arguments: Sequence[str], **options: Any) -> subprocess.CompletedProcess[Any]:
    return subprocess.run([*command(), *arguments], env=environment(), check=False, **options)


def tool_path(name: str) -> pathlib.Path | None:
    """The installed executable of `name`, or None when aqua.yaml does not pin it for this platform."""
    installed = run(["install", name], capture_output=True, text=True)
    if installed.returncode != 0:
        if "aren't found in configuration files" in installed.stderr:
            return None
        raise fetch_pinned.FetchError(f"aqua install {name}: {redact(installed.stderr).strip()}")
    found = run(["which", name], capture_output=True, text=True)
    if found.returncode != 0:
        raise fetch_pinned.FetchError(f"aqua which {name}: {redact(found.stderr).strip()}")
    return pathlib.Path(found.stdout.strip())


def main(argv: Sequence[str] | None = None) -> int:
    try:
        return run(list(sys.argv[1:] if argv is None else argv)).returncode
    except fetch_pinned.FetchError as error:
        print(f"FAIL aqua: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

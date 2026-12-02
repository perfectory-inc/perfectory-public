#!/usr/bin/env python3
"""What the release installed on the host, and what it no longer ships (W101c 2026-12-02, coordinator).

    release_installed.py prune <release dir> <manifest> [--keep <unit file>]... [--root <dir>] [--systemctl <cmd>]

foundation-release.sh installs every unit file the release ships (infra/systemd/*.service, *.timer, *.path) into
/etc/systemd/system, the admission drop-in of every job's service, and the release's tmpfiles files (infra/host/
tmpfiles.d, infra/tmpfiles) into /etc/tmpfiles.d. It never removed one a later release stopped shipping: after
the jobs that moved to AWS left the job list (root ADR-0623 note 2026-12-02) their units stayed on the host.

This keeps the list of what the release installed (the manifest, root's, under the deploy steps' state directory)
and, at each install, disables and removes what the manifest names that the release no longer ships, then records
what it ships now. With no manifest yet (the first run) what was installed is every file of ours there: the
foundation-* unit files, their 10-release-admission.conf drop-ins and the foundation-*.conf tmpfiles files. A unit
the caller keeps (`--keep`: the FLOOR unit when its config stopped its install) is never removed. The 50-* instance
drop-ins are instance-limits.sh's, which already removes what the release no longer ships; a directory a removal
empties goes, one holding a file we did not write stays.

Prints one `release-installed: removed <path>` line per removal. Exit 0, also when a unit could not be disabled
(its file is removed either way, and the caller's daemon-reload forgets it).
"""

from __future__ import annotations

import argparse
import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import job_units  # noqa: E402

UNITS = "etc/systemd/system"
TMPFILES = "etc/tmpfiles.d"
UNIT_SUFFIXES = (".service", ".timer", ".path")
ADMISSION = "10-release-admission.conf"
SCHEMA = "foundation-platform.release_installed.v1"


def admission_unit(service: str) -> str:
    """The unit a service's admission drop-in sits on: the template for an instance (as admission_dropin_unit)."""
    name, at, _ = service.partition("@")
    return f"{name}@.service" if at else service


def shipped(release: pathlib.Path, keep: list[str]) -> set[str]:
    """The paths, relative to the root, the release `release` installs."""
    paths = {f"{UNITS}/{unit.name}" for suffix in UNIT_SUFFIXES for unit in (release / "infra/systemd").glob(f"*{suffix}")}
    paths |= {f"{UNITS}/{name}" for name in keep}
    jobs = release / "orchestration/jobs.v1.json"
    services = [*job_units.registered_services(jobs), "foundation-lakehouse-migrate.service"] if jobs.is_file() else []
    paths |= {f"{UNITS}/{admission_unit(service)}.d/{ADMISSION}" for service in services}
    for directory in ("infra/host/tmpfiles.d", "infra/tmpfiles"):
        paths |= {f"{TMPFILES}/{conf.name}" for conf in (release / directory).glob("*.conf")}
    return paths


def ours_already(root: pathlib.Path) -> set[str]:
    """The first run's answer to what the release installed: every file of ours on the host."""
    units = root / UNITS
    found = {f"{UNITS}/{path.name}" for suffix in UNIT_SUFFIXES for path in units.glob(f"foundation-*{suffix}")}
    found |= {f"{UNITS}/{path.parent.name}/{path.name}" for path in units.glob(f"foundation-*.service.d/{ADMISSION}")}
    found |= {f"{TMPFILES}/{path.name}" for path in (root / TMPFILES).glob("foundation-*.conf")}
    return found


def read_manifest(manifest: pathlib.Path):
    if not manifest.is_file():
        return None
    document = json.loads(manifest.read_text(encoding="utf-8"))
    if document.get("schema_version") != SCHEMA or not isinstance(document.get("installed"), list):
        raise ValueError(f"{manifest} is not a {SCHEMA} manifest")
    return set(document["installed"])


def write_manifest(manifest: pathlib.Path, installed: set[str]) -> None:
    manifest.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    body = json.dumps({"schema_version": SCHEMA, "installed": sorted(installed)}, indent=2) + "\n"
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=manifest.parent, delete=False) as handle:
        handle.write(body)
    os.chmod(handle.name, 0o600)
    os.replace(handle.name, manifest)


def remove(root: pathlib.Path, relative: str, systemctl: list[str]) -> bool:
    path = root / relative
    if relative.startswith(f"{UNITS}/") and relative.endswith(UNIT_SUFFIXES) and "/" not in relative[len(UNITS) + 1:]:
        # A template cannot be disabled without an instance; its instances stop when their file goes.
        if "@." not in path.name:
            subprocess.run([*systemctl, "disable", "--now", path.name], check=False,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not path.is_file():
        return False
    path.unlink()
    if path.parent.name.endswith(".d"):
        try:
            path.parent.rmdir()
        except OSError:
            pass  # a file we did not write stays, and its directory with it
    return True


def prune(release: pathlib.Path, manifest: pathlib.Path, keep: list[str], root: pathlib.Path,
          systemctl: list[str]) -> list[str]:
    """Removes what the release installed before and ships no more; returns the removed paths."""
    now = shipped(release, keep)
    before = read_manifest(manifest)
    if before is None:
        before = ours_already(root)
    removed = [relative for relative in sorted(before - now) if remove(root, relative, systemctl)]
    write_manifest(manifest, now)
    return removed


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("command", choices=["prune"])
    parser.add_argument("release", type=pathlib.Path)
    parser.add_argument("manifest", type=pathlib.Path)
    parser.add_argument("--keep", action="append", default=[])
    parser.add_argument("--root", type=pathlib.Path, default=pathlib.Path("/"))
    parser.add_argument("--systemctl", default="systemctl")
    args = parser.parse_args(argv)
    for relative in prune(args.release, args.manifest, args.keep, args.root, args.systemctl.split()):
        print(f"release-installed: removed /{relative}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

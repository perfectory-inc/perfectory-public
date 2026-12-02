#!/usr/bin/env python3
"""Only the runs that decide no deploy judge main's whole tree for advisories (root ADR-0628).

2026-12-01: seven advisories were published against lockfiles main already had (RUSTSEC-2026-0620 in
consoles/dawneer, six npm GHSAs). Main's push runs judged the whole tree, so they turned red without a
commit changing anything, and the host's autodeploy (`scripts/deploy/release_checks.py`), which refuses
a commit when any of its check runs failed, refused every main commit after ec6cf85e.

The deploy gate counts every run but those it names as reports (`REPORT_EVENTS`: schedule, manual).
This runs `scripts/ci/osv-scan.sh` with stand-ins for `docker` and `cargo` under every event and fails
unless an event the deploy gate counts takes OSV-Scanner's PR mode (the pinned image, base against
head) and only a report event takes the whole-tree gate (`cargo xtask ci osv-gate`). It runs before the
repository ratchet in `required/repository`.
"""

from __future__ import annotations

import importlib.util
import os
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "ci" / "osv-scan.sh"
GATE = ROOT / "platforms" / "foundation-platform" / "scripts" / "deploy" / "release_checks.py"
# The events a pushed commit's or a change's checks come from; each decides a deploy unless the gate
# calls it a report.
EVENTS = ("pull_request", "merge_group", "push", "schedule", "workflow_dispatch")


def report_events() -> set[str]:
    spec = importlib.util.spec_from_file_location("release_checks", GATE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return set(module.REPORT_EVENTS)


def path_taken(event: str, work: Path) -> str:
    """`whole-tree`, `pr-mode` or what else the script did first under `event`."""
    bin_dir, log = work / "bin", work / "calls.log"
    bin_dir.mkdir(exist_ok=True)
    log.write_text("", encoding="utf-8")
    # Both succeed and write nothing: PR mode then stops at its self-test (a "scan" without a report
    # passes the planted advisory), before it would check out the base.
    for name in ("docker", "cargo"):
        stand_in = bin_dir / name
        stand_in.write_text(f'#!/usr/bin/env bash\necho "{name} $*" >>"{log.as_posix()}"\nexit 0\n', encoding="utf-8")
        stand_in.chmod(stand_in.stat().st_mode | stat.S_IXUSR)
    runner_temp = work / f"runner-{event}"
    runner_temp.mkdir()
    env = {**os.environ, "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}", "RUNNER_TEMP": str(runner_temp),
           "CHANGE_SCOPE_EVENT": event, "CHANGE_SCOPE_BASE": "HEAD"}
    # Its exit code is not the verdict (the stand-ins make every path fail somewhere); the first call is.
    subprocess.run(["bash", str(SCRIPT)], cwd=ROOT, env=env, capture_output=True, text=True,
                   encoding="utf-8", errors="replace", timeout=60, check=False)
    # scripts/ci/docker-pull.sh's own engine calls fetch the image; the first other call is the verdict.
    calls = [c for c in log.read_text(encoding="utf-8").splitlines() if not c.startswith(("docker image inspect", "docker pull"))]
    first = (calls or ["nothing"])[0]
    if first.startswith("cargo xtask ci osv-gate"):
        return "whole-tree"
    if first.startswith("docker run") and "osv-scanner-action" in first:
        return "pr-mode"
    return first


def main() -> int:
    reports = report_events()
    if not reports or not reports < set(EVENTS):
        print(f"FAIL osv-scan-events: release_checks.REPORT_EVENTS is {sorted(reports)}, not a part of {EVENTS}")
        return 1
    failures = []
    with tempfile.TemporaryDirectory() as scratch:
        for event in EVENTS:
            want = "whole-tree" if event in reports else "pr-mode"
            got = path_taken(event, Path(scratch))
            if got != want:
                failures.append(f"{event}: {got} (want {want})")
    if failures:
        for failure in failures:
            print(f"FAIL osv-scan-events: {failure}")
        print("An event that decides a deploy must judge only what its change brings (root ADR-0628).")
        return 1
    print(f"OK osv-scan-events: {', '.join(sorted(reports))} judge the whole tree; every other event its change")
    return 0


if __name__ == "__main__":
    sys.exit(main())

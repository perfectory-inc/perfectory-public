#!/usr/bin/env python3
"""Every output the pipeline makes has a producer that runs: an enabled host job or an AWS lane.

What failing this prevents: a host job was switched off (2026-12-10, host_scope=collection) while the
outputs it made had no AWS lane, and nothing noticed for 20 days. by_pnu_serving_bake was the only
producer of /parcels/by-pnu/, /buildings/by-pnu/ and six kinds' packs; its entry said "off" and every
check passed, because no check asked who makes the output now (coordinator 2026-12-16, W136).

An output is an asset of the declared definitions (platforms/foundation-platform/definitions) that is
`implemented` or `partial` and that a `feeds` edge points into, or a job's edge reaches (an edge merely
`planned` counts for neither). It is made by a job that carries an edge into it (the job list's `pipeline_graph_edges`, orchestration/jobs.v1.json). It runs when one
such job is a host job with `enabled: true`, or an AWS lane (config/aws-platform.contract.json
`collect.lanes`) that is not `paused`. Switching a host job off, deleting it or pausing a lane
while an output has no other running producer fails here, unless the output is a known gap.

The known gaps are tools/ci/outputs-without-a-producer.baseline.json: each names the output, an owner
and why. The list only shrinks: an output it names that has a running producer again fails until the
entry goes (`--shrink` drops those), and it cannot add one: a new gap goes in by hand, with an owner.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFINITIONS = Path("platforms/foundation-platform/definitions")
JOBS = Path("platforms/foundation-platform/orchestration/jobs.v1.json")
CONTRACT = Path("platforms/foundation-platform/config/aws-platform.contract.json")
BASELINE = Path("tools/ci/outputs-without-a-producer.baseline.json")
MADE = ("implemented", "partial")
NAME = "every-output-has-a-running-producer"


def edge_id(edge: dict) -> str:
    return f"{edge['from']}-to-{edge['to']}"


def outputs(root: Path, carried: dict) -> dict[str, set[str]]:
    """Output id -> the edges into it, for every made asset that a feeds edge points into or a job's edge reaches."""
    made, into, fed = set(), {}, set()
    for path in sorted((root / DEFINITIONS).glob("*.definition.json")):
        doc = json.loads(path.read_text(encoding="utf-8"))
        made |= {asset["id"] for asset in doc.get("assets", []) if asset.get("status") in MADE}
        for edge in doc.get("dependencies", []):
            if edge.get("status") == "planned":
                continue
            into.setdefault(edge["to"], set()).add(edge_id(edge))
            if edge.get("relation") == "feeds" or edge_id(edge) in carried:
                fed.add(edge["to"])
    return {output: into[output] for output in sorted(fed & made)}


def producers(root: Path) -> dict[str, list[tuple[str, bool]]]:
    """Edge id -> (job id, whether it runs) of every job that carries it."""
    jobs = json.loads((root / JOBS).read_text(encoding="utf-8"))
    lanes = json.loads((root / CONTRACT).read_text(encoding="utf-8"))["collect"]["lanes"]
    lane_runs = {job_id: lane.get("paused") is not True for job_id, lane in lanes.items()}
    carried = {}
    for job in jobs.get("jobs", []) + jobs.get("aws_jobs", []):
        runs = job.get("enabled") is True or lane_runs.get(job["id"], False)
        for edge in job.get("pipeline_graph_edges", []):
            carried.setdefault(edge, []).append((job["id"], runs))
    return carried


def without_producer(root: Path) -> dict[str, list[str]]:
    """Output id -> the jobs that carry an edge into it (none of them runs), for every output with no running one."""
    carried = producers(root)
    found = {}
    for output, edges in outputs(root, carried).items():
        jobs = [each for edge in sorted(edges) for each in carried.get(edge, [])]
        if not any(runs for _, runs in jobs):
            found[output] = sorted({job_id for job_id, _ in jobs})
    return found


def load_baseline(path: Path) -> dict[str, dict]:
    if not path.is_file():
        return {}
    return {entry["output"]: entry for entry in json.loads(path.read_text(encoding="utf-8")).get("gaps", [])}


def write_baseline(path: Path, gaps: dict[str, dict]) -> None:
    data = json.loads(path.read_text(encoding="utf-8"))
    data["gaps"] = [gaps[output] for output in sorted(gaps)]
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("root", nargs="?", default=str(ROOT))
    parser.add_argument("--shrink", action="store_true", help="drop the known gaps that have a running producer again")
    args = parser.parse_args()
    root = Path(args.root)
    found = without_producer(root)
    known = load_baseline(root / BASELINE)
    problems = []
    for output, jobs in found.items():
        if output not in known:
            made_by = ", ".join(jobs) if jobs else "no job"
            problems.append(f"{output}: made by {made_by}, and none of them runs (an enabled host job or an unpaused "
                            "AWS lane). Give it an AWS lane before the host job goes off, or name the gap with an owner "
                            f"in {BASELINE.as_posix()}")
    for output, entry in known.items():
        if not str(entry.get("owner", "")).strip() or not str(entry.get("reason", "")).strip():
            problems.append(f"{output}: the known gap names no owner or no reason")
    healed = sorted(set(known) - set(found))
    if healed and args.shrink:
        write_baseline(root / BASELINE, {output: entry for output, entry in known.items() if output in found})
        print(f"{NAME}: dropped {', '.join(healed)} from {BASELINE.as_posix()}")
    elif healed:
        problems.append(f"{', '.join(healed)}: listed as a gap but made by a running producer now; remove the "
                        f"entries (python scripts/guard/{NAME}.py --shrink)")
    if problems:
        print(f"FAIL {NAME}:", *problems, sep="\n  ", file=sys.stderr)
        return 1
    print(f"OK {NAME}: {len(known)} known gaps")
    return 0


if __name__ == "__main__":
    sys.exit(main())

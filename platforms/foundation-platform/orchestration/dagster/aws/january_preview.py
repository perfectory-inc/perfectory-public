"""The January run's preview (coordinator 2026-12-19): what approving every lane code-changed-lanes lists starts, before
anything runs, so the owner decides once.

    python3 january_preview.py <code-changed-lanes rows.jsonl> <head listing.json>

The rows are prod-check code-changed-lanes' output (prod_check.py: it prices each candidate and each load downstream of
one, plans them here, and lists the deployment's sensors and schedules); the listing is
`scripts/ci/dagster_defs_diff.py list` of the code that will run then. It prints one Markdown table: each lane in the order Dagster starts them, how many runs it
takes, each run's price at its size and at the size its runs' peak memory needs (`fits`), the totals, and the sensors
and schedules whose names the change moves (a name the deployment does not know starts at its code default, so one
that defaults to RUNNING starts runs on its own; a name it loses takes its state with it).

The plan follows the lanes' one condition (definitions.start_condition): a load starts when its own code changed
(CODE_CHANGED, the approval lets it run) or an input's data version changed since its last start, once neither it nor
any lane it reads is in progress. Each lane's sensor ticks on its own, so lanes whose turn comes at the same moment may
start together (`together`: the most runs, a downstream candidate also runs before its inputs are rebuilt) or upstream
first (the fewest); the preview gives both. A collector's code change starts nothing (its beat runs it with the new code
the next day), and every rebuild is taken to change its rows, so each figure is an upper bound in that direction. The
queue's limit on runs at once is not modelled: the hours are the least the plan takes.
"""

from __future__ import annotations

import json
import sys


def lane_graph(nodes, lanes):
    """{lane: the other lanes whose assets its assets read}, from Dagster's asset nodes (assetKey, jobNames,
    dependencyKeys); an asset belongs to the lane whose `<lane>_job` holds it."""
    lane_of = {}
    for node in nodes:
        for job in node.get("jobNames") or []:
            if job.endswith("_job") and job.removesuffix("_job") in lanes:
                lane_of[tuple(node["assetKey"]["path"])] = job.removesuffix("_job")
    upstream = {}
    for node in nodes:
        lane = lane_of.get(tuple(node["assetKey"]["path"]))
        for dependency in node.get("dependencyKeys") or []:
            source = lane_of.get(tuple(dependency["path"]))
            if lane and source and source != lane:
                upstream.setdefault(lane, set()).add(source)
    return upstream


def downstream(candidates, upstream, loads):
    """The loads that read, directly or through other loads, a lane in `candidates`, other than the candidates."""
    below = {}
    for lane, sources in upstream.items():
        for source in sources:
            below.setdefault(source, set()).add(lane)
    found, todo = set(), list(candidates)
    while todo:
        for lane in below.get(todo.pop(), ()):
            if lane in loads and lane not in candidates and lane not in found:
                found.add(lane)
                todo.append(lane)
    return found


def order(lanes, upstream):
    """{lane: its step}: 0 for a lane that reads none of `lanes`, else one more than the latest it reads."""
    steps = {}

    def step(lane):
        if lane not in steps:
            steps[lane] = 1 + max((step(source) for source in upstream.get(lane, ()) if source in lanes), default=-1)
        return steps[lane]

    for lane in lanes:
        step(lane)
    return steps


def simulate(started, lanes, upstream, loads, hours, together):
    """({lane: runs}, hours until the last ends) when the loads in `started` are approved at once; `lanes` are those
    the plan holds (`started` and what reads them), `hours` each lane's run (a missing one takes none)."""
    pending, changed, running, now = set(started), set(), {}, 0.0
    runs = dict.fromkeys(lanes, 0)
    steps = order(lanes, upstream)
    while True:
        begun = []
        for lane in sorted(lanes, key=lambda each: (steps[each], each)):
            if lane in running or not (lane in pending or lane in changed):
                continue
            busy = set(running) | (set() if together else set(begun))
            if not busy & upstream.get(lane, set()):
                begun.append(lane)
        for lane in begun:
            pending.discard(lane)
            changed.discard(lane)
            runs[lane] += 1
            running[lane] = now + (hours.get(lane) or 0.0)
        if not running:
            return runs, round(now, 2)
        now = min(running.values())
        for lane in [lane for lane, end in running.items() if end == now]:
            del running[lane]
            changed |= {reader for reader in lanes if reader in loads and lane in upstream.get(reader, set())}


def plan(candidates, upstream, loads, hours):
    """The plan's lanes: {lane: (step, fewest runs, most runs)}, and its (fewest, most) hours."""
    started = {lane for lane in candidates if lane in loads}
    lanes = started | downstream(started, upstream, loads)
    fewest, least_hours = simulate(started, lanes, upstream, loads, hours, together=False)
    most, most_hours = simulate(started, lanes, upstream, loads, hours, together=True)
    steps = order(lanes, upstream)
    return {lane: (steps[lane], fewest[lane], most[lane]) for lane in lanes}, (least_hours, most_hours)


def renamed_instigators(deployed, head):
    """(names the deployment lacks that start RUNNING by default, `name (status)` of those the deployment has that the
    code lost). `deployed` are its sensors and schedules (name, status), `head` a listing's default_status."""
    now = {entry["name"]: entry["default_status"] for entry in head}
    known = {row["name"]: row["status"] for row in deployed}
    starting = sorted(name for name, status in now.items() if name not in known and status == "RUNNING")
    return starting, [f"{name} ({status})" for name, status in sorted(known.items()) if name not in now]


def rows_of(path):
    """The JSON object lines of a prod-check output file."""
    with open(path, encoding="utf-8") as file:
        return [json.loads(line) for line in file if line.strip().startswith("{")]


def usd(value):
    return "?" if value is None else f"{value:.2f}"


def runs(fewest, most):
    return str(most) if fewest == most else f"{fewest}~{most}"


def render(priced, head):
    """The preview as Markdown lines: `priced` the code-changed-lanes rows, `head` the listing of the code that will run."""
    deployed = next(row for row in priced if "instigators" in row)["instigators"]
    lanes = [row for row in priced if "lane" in row and "plan" in row]
    summary = next(row for row in priced if "lanes" in row and "plan" in row)["plan"]
    lines = ["| 순서 | 레인 | 왜 | 번 | 1번 시간 | 크기 → 맞는 크기 | 1번 USD | 맞는 크기 1번 USD | 합 USD |",
             "|---|---|---|---|---|---|---|---|---|"]
    for row in sorted(lanes, key=lambda each: (each["plan"]["step"], each["lane"])):
        step = row["plan"]
        why = "하류(입력 바뀜)" if row.get("downstream_of") else "코드 바뀜(승인)"
        total = (None if row["usd_estimate"] is None else
                 f"{row['usd_estimate'] * step['runs'][0]:.2f}~{row['usd_estimate'] * step['runs'][1]:.2f}")
        lines.append(f"| {step['step']} | {row['lane']} | {why} | {runs(*step['runs'])} | "
                     f"{'?' if row['longest_run_hours'] is None else row['longest_run_hours']}h | "
                     f"{row['size']} → {row.get('fits') or '?'} | {usd(row['usd_estimate'])} | "
                     f"{usd(row.get('usd_at_fits'))} | {total or '?'} |")
    lines += ["", f"- 레인 {len(lanes)}개, 실행 {runs(*summary['runs'])}번, "
                  f"합계 {summary['usd'][0]:.2f}~{summary['usd'][1]:.2f} USD (맞는 크기면 "
                  f"{summary['usd_at_fits'][0]:.2f}~{summary['usd_at_fits'][1]:.2f}), 걸리는 시간 최소 "
                  f"{summary['hours'][0]}~{summary['hours'][1]}시간(한 번에 도는 실행 수 제한은 빼고 셈)",
              f"- 값 없는 레인(최근 성공 실행 없음): {', '.join(summary['unpriced']) or '없음'}",
              f"- 다음 날 박자에 새 코드로 도는 수집 레인(승인으로 뜨지 않음): {', '.join(summary['beat']) or '없음'}"]
    starting, lost = renamed_instigators(deployed, head)
    running = sorted(f"{row['kind']} {row['name']}" for row in deployed if row["runs"] and row["status"] == "RUNNING")
    lines += ["", "| 센서·일정 대조 | 수 | 이름 |", "|---|---|---|",
              f"| 지금 RUNNING(실행을 거는 것) | {len(running)} | {', '.join(running) or '-'} |",
              f"| 새 코드에만 있고 기본이 RUNNING(배포하면 저절로 돎) | {len(starting)} | {', '.join(starting) or '-'} |",
              f"| 배포본에만 있음(이름이 바뀌면 상태를 잃음) | {len(lost)} | {', '.join(lost) or '-'} |"]
    return lines


def main(argv):
    if len(argv) != 3:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    with open(argv[2], encoding="utf-8") as file:
        head = json.load(file)["default_status"]
    print("\n".join(render(rows_of(argv[1]), head)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

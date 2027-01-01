"""The January run's preview (coordinator 2026-12-19): what approving every lane code-changed-lanes lists starts, before
anything runs, so the owner decides once.

    python3 january_preview.py <code-changed-lanes rows.jsonl> <head listing.json>

The rows are prod-check code-changed-lanes' output (prod_check.py: it prices each candidate and each load downstream of
one, plans them here, and lists the deployment's sensors and schedules); the listing is
`scripts/ci/dagster_defs_diff.py list` of the code that will run then. It prints one Markdown table: each lane in the order Dagster starts them, how many runs it
takes, each run's price at its size and at the size its runs' peak memory needs (`fits`), the totals, and the sensors
and schedules whose names the change moves (a name the deployment does not know starts at its code default, so one
that defaults to RUNNING starts runs on its own; a name it loses takes its state with it).

The plan is approved_rebuilds.py's: each approved load and each load below one runs once (a run per 시도 for a lane
cut into 시도, taking turns in its pool), after every lane of the plan it reads has ended, so the hours are the plan's longest chain. A
collector's code change starts nothing (its beat runs it with the new code the next day). A lane with no recent
successful run is priced from the lanes like it (estimate) and marked 추정. The queue's limit on runs at
once is not modelled: the hours are the least the plan takes. The switch of the serving edition, one more run of its
lane at the end (approved_rebuilds.SWITCH), is not in the table.

After the plan comes the launch check (contract checks.acceptance, prod_check.acceptance_plan): each lane whose command
verifies, run once for one 시도 when every build and bake has ended, side by side, each priced from its runs that
verified that 시도 or else at the cost it is held to (marked 상한).
"""

from __future__ import annotations

import json
import sys


# A task's memory holds 1.5 times its runs' measured peak, the rule the contract's size_reason sizes by.
SIZE_MARGIN = 1.5


def fitting_size(classes, peak):
    """The size class of least memory that holds SIZE_MARGIN times `peak`; None without a peak or a class that holds it."""
    if peak is None:
        return None
    fits = [(size["memory"], size["cpu"], name) for name, size in classes.items() if size["memory"] >= SIZE_MARGIN * peak]
    return min(fits)[2] if fits else None


def fit(classes, size_name, hours, hourly, used):
    """The size a lane's runs need and its price there (`hourly`, {size: its hourly price}). `used` is each run's (seconds, peak MiB, CPU seconds or None).
    A size is read only from runs that did the lane's work: with none at least half the priced `hours` long, the peak
    is a held run's (a national load of 12.6 hours beside held runs of 252 MiB) and `fits` is None. Fewer vCPUs than
    the longest run used make it as much longer; a run with no CPU count is taken to have used all it had."""
    seconds, _, cpu_seconds = max(used, default=(0.0, None, None), key=lambda run: run[0])
    peak = max((run[1] for run in used), default=None)
    measured = hours is not None and seconds >= hours * 3600 / 2
    fits = fitting_size(classes, peak) if measured else None
    vcpus = round(cpu_seconds / seconds, 2) if cpu_seconds is not None and seconds else None
    at_fits = None
    if fits is not None:
        busy = classes[size_name]["cpu"] / 1024 if vcpus is None else vcpus
        at_fits = round(hourly[fits] * hours * max(1.0, busy / (classes[fits]["cpu"] / 1024)), 2)
    return {"peak_rss_mib": peak, "peak_run_hours": round(seconds / 3600, 2), "vcpus_used": vcpus, "fits": fits,
            "usd_at_fits": at_fits}


def estimate(rows, lanes, hourly):
    """Prices each row with no recent successful run from the lanes like it (owner's preview, coordinator 2026-12-19), at
    its own hourly price (`hourly`, {lane: its run's}):
    the median longest run of the priced rows whose lanes run the same command, else the same size class, marked
    `estimated_from`; a row with neither stays unpriced."""
    priced = [row for row in rows.values() if row["longest_run_hours"] is not None and not row.get("estimated_from")]
    for row in rows.values():
        if row["longest_run_hours"] is not None:
            continue
        lane = lanes[row["lane"]]
        for field in ("command", "size"):
            peers = sorted(other["longest_run_hours"] for other in priced if lanes[other["lane"]].get(field) == lane.get(field))
            if peers:
                hours = peers[len(peers) // 2]
                row.update(longest_run_hours=hours, usd_estimate=round(hourly[row["lane"]] * hours, 2),
                           usd_at_fits=None, estimated_from=f"{field} {lane.get(field)} median of {len(peers)}")
                break


def lanes_of(node, lanes):
    """The lanes an asset node belongs to: each whose job `<lane>_job`, or a tile lane's `<lane>_prefixes`, holds it."""
    held = {job.removesuffix(suffix) for job in node.get("jobNames") or [] for suffix in ("_job", "_prefixes")
            if job.endswith(suffix)}
    return sorted(held & set(lanes))


def lane_graph(nodes, lanes):
    """{lane: the other lanes whose assets its assets read}, from Dagster's asset nodes (assetKey, jobNames,
    dependencyKeys)."""
    lane_of = {}
    for node in nodes:
        for lane in lanes_of(node, lanes):
            lane_of[tuple(node["assetKey"]["path"])] = lane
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


def plan(candidates, upstream, loads, hours):
    """The plan of approving `candidates` (approved_rebuilds.py): {lane: its step} of each approved load and each load
    below one, and the hours until the last ends, each lane starting when every lane of the plan it reads has ended
    (`hours` each lane's run; a missing one takes none)."""
    started = {lane for lane in candidates if lane in loads}
    lanes = started | downstream(started, upstream, loads)
    steps = order(lanes, upstream)
    finish = {}
    for lane in sorted(lanes, key=lambda each: (steps[each], each)):
        finish[lane] = max((finish[source] for source in upstream.get(lane, ()) if source in lanes),
                           default=0.0) + (hours.get(lane) or 0.0)
    return steps, round(max(finish.values(), default=0.0), 2)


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
        guess = " 추정" if row.get("estimated_from") else ""
        total = None if row["usd_estimate"] is None else row["usd_estimate"] * step["runs"]
        lines.append(f"| {step['step']} | {row['lane']} | {why} | {step['runs']} | "
                     f"{'?' if row['longest_run_hours'] is None else row['longest_run_hours']}h{guess}"
                     f"{' (' + row['per_sido'] + ')' if row.get('per_sido') else ''} | "
                     f"{row['size']} → {row.get('fits') or '?'} | {usd(row['usd_estimate'])}{guess} | "
                     f"{usd(row.get('usd_at_fits'))} | {usd(total)}{guess} |")
    estimated = sorted(f"{row['lane']} ({row['estimated_from']})" for row in lanes if row.get("estimated_from"))
    lines += ["", f"- 레인 {len(lanes)}개, 실행 {summary['runs']}번(레인마다 한 번, 시도마다 따로 도는 레인은 시도 수만큼), "
                  f"합계 {summary['usd']:.2f} USD (맞는 크기면 {summary['usd_at_fits']:.2f}), 걸리는 시간 최소 "
                  f"{summary['hours']}시간(가장 긴 줄기; 한 번에 도는 실행 수 제한은 빼고 셈)",
              f"- 추정한 레인(최근 성공 실행 없음, 비슷한 레인의 시간): {', '.join(estimated) or '없음'}",
              f"- 값 없는 레인: {', '.join(summary['unpriced']) or '없음'}",
              f"- 다음 날 박자에 새 코드로 도는 수집 레인(승인으로 뜨지 않음): {', '.join(summary['beat']) or '없음'}"]
    starting, lost = renamed_instigators(deployed, head)
    running = sorted(f"{row['kind']} {row['name']}" for row in deployed if row["runs"] and row["status"] == "RUNNING")
    lines += ["", "| 센서·일정 대조 | 수 | 이름 |", "|---|---|---|",
              f"| 지금 RUNNING(실행을 거는 것) | {len(running)} | {', '.join(running) or '-'} |",
              f"| 새 코드에만 있고 기본이 RUNNING(배포하면 저절로 돎) | {len(starting)} | {', '.join(starting) or '-'} |",
              f"| 배포본에만 있음(이름이 바뀌면 상태를 잃음) | {len(lost)} | {', '.join(lost) or '-'} |"]
    acceptance = next((row["acceptance"] for row in priced if "acceptance" in row), None)
    if acceptance:
        lines += ["", f"| 출시 확인(위 계획이 다 끝난 뒤 한 번, 시도 {acceptance['sido']}) | 크기 | 1번 시간 | USD |",
                  "|---|---|---|---|"]
        for row in acceptance["lanes"]:
            bound = "" if row["measured"] else " 상한"
            lines.append(f"| {row['lane']} | {row['size']} | {row['hours']}h{bound} | {usd(row['usd'])}{bound} |")
        lines.append(f"- 확인 {len(acceptance['lanes'])}번(레인마다 한 번, 서로 다른 작업이라 나란히), 합계 "
                     f"{usd(acceptance['usd'])} USD, 걸리는 시간 최대 {acceptance['hours']}시간; 띄우기는 레인마다 "
                     f"prod-check launch-run (verify_sido {acceptance['sido']}), "
                     + ("승인됨" if acceptance["approved"] else
                        "승인 전(checks.acceptance.approved 없음: launch.lanes 에 없는 레인은 거부)"))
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

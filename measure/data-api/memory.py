"""Where the data API's memory stops, and how small a task answers as quickly as the one it has now.

The service and the search engine stand together under one task's memory, as in production, with the CPU of half a Fargate
vCPU and the disk of a task. First as many different places as it takes until the memory no longer grows; then the same
questions at the same moments for every size, while a newer copy of the parcels takes the first one's place.
usage: memory.py <nation directory> <edge directory> <task MiB> <questions a second>"""

import http.client
import json
import os
import pathlib
import random
import statistics
import subprocess
import sys
import threading
import time
import urllib.parse

import ask
import duckdb

SIZE, RATE = int(sys.argv[3]), float(sys.argv[4])
SLICE = "bench.slice"
# What the task's other parts hold when the engine opens (production's line says 2,469,606,195 bytes of 4,096 MiB).
OTHERS_MIB = 171
# The service asks the store at its start and every 300 s from then.
TICK = 300
# A core of the runner does what two of Fargate's do (the Dagster daemon at rest: 3.5 s a minute here, 6.9 there).
QUOTA = 25


def held():
    """The task's memory: each container's own, the files it keeps in memory, the whole."""
    of = pathlib.Path("/sys/fs/cgroup") / SLICE
    stat = {name: ask.group(name, "memory.stat") for name in ("api", "engine")}
    return {
        "api": int(stat["api"]["anon"]) >> 20,
        "engine": int(stat["engine"]["anon"]) >> 20,
        "files": sum(int(one["file"]) for one in stat.values()) >> 20,
        "task": int((of / "memory.current").read_text()) >> 20,
    }


def events():
    of = pathlib.Path("/sys/fs/cgroup") / SLICE
    counts = dict(line.split() for line in (of / "memory.events").read_text().splitlines())
    return {name: int(counts[name]) for name in ("max", "oom", "oom_kill")}


def cpu():
    of = pathlib.Path("/sys/fs/cgroup") / SLICE
    return int(dict(line.split() for line in (of / "cpu.stat").read_text().splitlines())["usage_usec"]) / 1e6


def ask_one(kept, path):
    """The status of one answer; a connection refused or cut is a failure too."""
    try:
        kept.request("GET", path)
        answer = kept.getresponse()
        answer.read()
        return answer.status
    except (OSError, http.client.HTTPException):
        kept.close()
        return 0


def question(rng, parcel):
    """One of what a map and a land's panel ask, by their shares."""
    code, lot = parcel["pnu"][:10], f"{int(parcel['pnu'][11:15])}-{int(parcel['pnu'][15:])}"
    town = f"나{(int(code[2:5]) - 110) // 10}시 " + (f"라{int(code[8:]) - 20}리" if code[8:] != "00" else f"다{int(code[5:8]) - 101}동")
    return rng.choices(
        (
            f"/v1/places/{parcel['place_id']}",
            f"/v1/places:lookup?pnu={parcel['pnu']}",
            f"/v1/places/{parcel['place_id']}/nearby",
            f"/v1/places/{parcel['place_id']}/building-sites",
            f"/v1/deals?kind=land&legal_dong_code={code}",
            f"/v1/deals?kind=factory&legal_dong_code={code}",
            f"/v1/search?q={urllib.parse.quote(f'{town} {lot}')}",
            f"/v1/search?q={urllib.parse.quote(''.join(rng.choices('가나다라마바사아자차카타파하', k=3)) + '금속')}",
        ),
        (25, 15, 15, 5, 10, 10, 10, 10),
    )[0]


def fill(parcels, began):
    """Asks different places of the whole nation until the service's memory stands still for 40 s."""
    stop, asked = threading.Event(), [0] * 12

    def worker(nth):
        rng, kept = random.Random(nth), http.client.HTTPConnection("127.0.0.1", ask.API, timeout=30)
        while not stop.is_set():
            ask_one(kept, question(rng, parcels[rng.randrange(len(parcels))]))
            asked[nth] += 1

    for nth in range(len(asked)):
        threading.Thread(target=worker, args=(nth,), daemon=True).start()
    seen = []
    while time.time() - began < TICK - 60:
        time.sleep(5)
        seen.append(held())
        print(f"  {time.time() - began:4.0f} s  {sum(asked):6,} asked  {json.dumps(seen[-1])}", flush=True)
        if len(seen) > 12 and seen[-1]["api"] - seen[-9]["api"] < 8:
            break
    stop.set()
    time.sleep(2)
    print(f"== filled {SIZE}: {json.dumps(seen[-1])}, most {max(one['api'] for one in seen)} MB of the service's own after {sum(asked):,} questions; {json.dumps(events())}", flush=True)


def timed(popular, parcels, began):
    """The same questions at the same moments for every size: four of five of a hundred towns, one of anywhere."""
    rng = random.Random(11)
    start, end = time.time() + 1, began + TICK + 1200
    plan = []
    at = start
    while at < end:
        plan.append((at, question(rng, rng.choice(popular if rng.random() < 0.8 else parcels))))
        at += rng.expovariate(RATE)
    answers, turn, lock, over = [], iter(plan), threading.Lock(), [end]

    def worker():
        kept = http.client.HTTPConnection("127.0.0.1", ask.API, timeout=30)
        while True:
            with lock:
                due, path = next(turn, (None, None)) if time.time() < over[0] else (None, None)
            if due is None:
                return
            time.sleep(max(0, due - time.time()))
            status = ask_one(kept, path)
            answers.append((due, (time.time() - due) * 1000, status, path))

    workers = [threading.Thread(target=worker) for _ in range(48)]
    for one in workers:
        one.start()
    seen, used, last = [], cpu(), time.time()
    while any(one.is_alive() for one in workers):
        time.sleep(10)
        now, spent = time.time(), cpu()
        seen.append(held() | {"at": round(now - began - TICK), "cpu": round((spent - used) / (now - last) / (QUOTA / 100), 2)})
        window = [ms for due, ms, _, _ in answers if last <= due + ms / 1000 < now]
        print(f"  {json.dumps(seen[-1])} {len(window)} answered, p50 {statistics.median(window) if window else 0:.0f} most {max(window, default=0):.0f} ms", flush=True)
        used, last = spent, now
        # A minute and a half after the swap says how it is again.
        if over[0] == end and "a newer copy is in service" in subprocess.run(["docker", "logs", "--tail", "400", "api"], check=False, capture_output=True, text=True).stdout:
            over[0] = now + 90
    taken = subprocess.run(["docker", "logs", "--timestamps", "api"], check=False, capture_output=True, text=True).stdout
    swapped = [line for line in taken.splitlines() if "a newer copy is in service" in line]
    print("  " + (swapped[0][:200] if swapped else "NO NEWER COPY WAS TAKEN"), flush=True)
    at = time.mktime(time.strptime(swapped[0][:19], "%Y-%m-%dT%H:%M:%S")) - time.timezone if swapped else end
    for name, low, high in (("before", start, began + TICK), ("while the newer is taken", began + TICK, at), ("after", at, end + 60)):
        of = sorted(ms for due, ms, _, _ in answers if low <= due < high)
        failed = [status for due, _, status, _ in answers if low <= due < high and status not in (200, 303)]
        if of:
            print(f"== {SIZE} MiB, {name}: {len(of)} asked, p50 {statistics.median(of):.0f}, p95 {of[int(len(of) * 0.95)]:.0f}, most {of[-1]:.0f} ms, {len(failed)} failed {sorted(set(failed))}", flush=True)
    most = {name: max(one[name] for one in seen) for name in ("api", "engine", "task")}
    print(f"== {SIZE} MiB: most held {json.dumps(most)} MB; {json.dumps(events())}", flush=True)


def main():
    ask.SLICE, ask.TASK_MIB = SLICE, SIZE - OTHERS_MIB
    read = lambda name: json.loads((ask.NATION / f"ask-{name}.json").read_text())
    leaves, complexes, parcels = read("leaves"), read("complexes"), read("parcels")
    held_images = ask.images()
    meilisearch = next(digest for name, digest in held_images.items() if "meilisearch" in name)
    # The names are taken in outside the task's limits, as a task takes them in ready made.
    ask.engine_up(meilisearch)
    ask.index(ask.names(leaves, complexes, parcels))
    ask.run("docker", "rm", "--force", "engine")
    for name in ("code-location", "meilisearch"):
        image = next(digest for held_name, digest in held_images.items() if name in held_name)
        ask.run("docker", "pull", "--quiet", image)
        print(f"{name}: {int(ask.run('docker', 'image', 'inspect', '--format', '{{.Size}}', image)):,} bytes on disk", flush=True)
    print("the names' own files: " + ask.run("sudo", "du", "-sh", str(ask.NATION / "names")), flush=True)
    towns = random.Random(2).sample([leaf["code"] for leaf in leaves], 100)
    with duckdb.connect(str(ask.NATION / "parcels.duckdb"), read_only=True) as copy:
        rows = " OR ".join(f"(pnu >= '{code}' AND pnu < '{code}~')" for code in towns)
        popular = [{"pnu": pnu, "place_id": place} for pnu, place in copy.execute(f"SELECT pnu, place_id FROM parcel_codes WHERE {rows}").fetchall()]
    print(f"{len(popular):,} parcels in a hundred towns", flush=True)
    unit = f"[Slice]\nMemoryMax={SIZE}M\nMemorySwapMax=0\nMemoryAccounting=yes\nCPUAccounting=yes\nIOAccounting=yes\n"
    subprocess.run(["sudo", "tee", f"/etc/systemd/system/{SLICE}"], input=unit, text=True, check=True, stdout=subprocess.DEVNULL)
    ask.run("sudo", "systemctl", "daemon-reload")
    ask.run("sudo", "systemctl", "start", SLICE)
    disk = str(ask.NATION)
    ask.run("sudo", "systemctl", "set-property", "--runtime", SLICE, f"IOReadBandwidthMax={disk} 125M", f"IOWriteBandwidthMax={disk} 125M", f"IOReadIOPSMax={disk} 3000")
    ask.engine_up(meilisearch, "--cgroup-parent", SLICE)
    store = {"FOUNDATION_PLATFORM_DATA_API_COPY_STORE": "bench-work", "FOUNDATION_PLATFORM_DATA_API_COPY_REGION": "ap-northeast-2", "FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX": "serving/",
             "AWS_ACCESS_KEY_ID": "synthetic", "AWS_SECRET_ACCESS_KEY": "synthetic", "AWS_REGION": "ap-northeast-2"}
    began = time.time()
    ask.api_up(held_images["code-location"], "--cgroup-parent", SLICE, **store)
    print(f"open after {time.time() - began:.0f} s; {json.dumps(held())}", flush=True)
    # The same bytes under another name: a newer copy to the service.
    record = json.loads((ask.NATION / "parcels.json").read_text())
    kept = ask.EDGE / "work/serving/all"
    kept.mkdir(parents=True, exist_ok=True)
    key = f"serving/all/parcels-{record['sha256']}.duckdb"
    os.link(ask.NATION / "parcels.duckdb", kept / f"parcels-{record['sha256']}.duckdb")
    (kept / "parcels.json").write_text(json.dumps(record | {"key": key}))
    fill(parcels, began)
    ask.run("sudo", "systemctl", "set-property", "--runtime", SLICE, f"CPUQuota={QUOTA}%")
    timed(popular, parcels, began)


if __name__ == "__main__":
    main()

"""What a new server spends on the names' index before its first answer, and what the index is made of. Every name here is
made up; there are as many of each kind as in production. usage: start.py <engine image> <contract>"""
import json
import pathlib
import random
import shutil
import subprocess
import sys
import time
import urllib.request

IMAGE, CONTRACT = sys.argv[1], json.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
KEY, PORT, INDEX = "synthetic-synthetic-synthetic", 7700, CONTRACT["index"]
ROOT = pathlib.Path("/tmp/names")
rng = random.Random(7)
INITIAL = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"
SYLLABLES = [chr(0xAC00 + (initial * 21 + vowel) * 28 + last) for initial in range(19) for vowel in (0, 4, 8, 13, 18, 20) for last in (0, 4, 21)]
TRADES = ["산업", "금속", "정밀", "테크", "화학", "전자", "기계", "식품", "물산", "플라스틱", "엔지니어링", "하이텍", "제2공장", "코리아"]


def run(*args, quiet=False):
    done = subprocess.run(args, check=not quiet, capture_output=True, text=True)
    return done.stdout.strip()


def ask(path, body=None, method="GET", kind="application/json"):
    asked = urllib.request.Request(f"http://127.0.0.1:{PORT}{path}", data=body, method=method, headers={"Authorization": f"Bearer {KEY}", "Content-Type": kind})
    with urllib.request.urlopen(asked, timeout=120) as answer:
        return json.loads(answer.read())


def names():
    def chosung(text):
        return "".join(INITIAL[(ord(c) - 0xAC00) // 588] if 0xAC00 <= ord(c) <= 0xD7A3 else c for c in text if not c.isspace())

    def made(kind, nth, name, display, code, **more):
        lat, lon = 34 + rng.random() * 4, 126 + rng.random() * 3
        return {"id": f"{kind}-{nth}", "name_id": f"{kind}:{nth}", "kind": kind, "name": name, "display_name": display, "aliases": [], "chosung": chosung(name), "sido": code[:2],
                "sigungu": code[:5], "legal_dong_code": code, "place_id": None, "complex_id": None, "_geo": {"lat": lat, "lng": lon}, "register": None, **more}

    def word(least, most):
        return "".join(rng.choices(SYLLABLES, k=rng.randint(least, most)))

    sidos = [word(2, 2) + "도" for _ in range(17)]
    towns = [(rng.randrange(17), word(2, 2) + rng.choice("시군구")) for _ in range(250)]
    dongs = [(rng.randrange(250), word(2, 3) + rng.choice("동읍면")) for _ in range(5_000)]
    places = [f"{sidos[towns[town][0]]} {towns[town][1]} {dong}" for town, dong in dongs]
    codes = [f"{10 + towns[town][0]}{town % 900 + 100:03d}{nth % 900 + 100:03d}00" for nth, (town, _) in enumerate(dongs)]
    out = [made("region", f"s{nth}", name, name, f"{10 + nth}00000000") for nth, name in enumerate(sidos)]
    out += [made("region", f"t{nth}", name, f"{sidos[of]} {name}", f"{10 + of}{nth % 900 + 100:03d}00000") for nth, (of, name) in enumerate(towns)]
    out += [made("region", f"d{nth}", dong, places[nth], codes[nth]) for nth, (_, dong) in enumerate(dongs)]
    for nth in range(15_000):
        at = nth % 5_000
        name = word(1, 2) + "리"
        out.append(made("region", f"r{nth}", name, f"{places[at]} {name}", codes[at][:8] + f"{nth // 5_000 + 21}"))
    for nth in range(1_300):
        name = word(2, 3) + rng.choice(["일반산업단지", "국가산업단지", "농공단지"])
        out.append(made("complex", nth, name, name, codes[nth], complex_id=f"{nth:08x}-0000-4000-8000-000000000000"))
    for nth in range(178_500):
        at = rng.randrange(5_000)
        name = word(2, 3) + (rng.choice(["로", "길"]) if nth % 3 == 0 else f"로{rng.randint(1, 300)}번길")
        out.append(made("road", nth, name, " ".join(places[at].split()[:2]) + f" {name}", codes[at][:5] + "00000"))
    for nth in range(409_239 - len(out)):
        at = rng.randrange(5_000)
        name = rng.choice(["", "(주)", "주식회사 "]) + word(2, 4) + rng.choice(TRADES)
        out.append(made("factory", nth, name, f"{name} {places[at]}", codes[at], place_id=f"{nth:08x}-0000-5000-8000-{at:012x}", register=f"{nth:015d}"))
    return out


def up(data, *more, cpus=None):
    """The engine on the directory `data`: the seconds until it answers and the CPU it used till then."""
    run("docker", "rm", "--force", "engine", quiet=True)
    limit = ["--cpus", str(cpus), "--memory", "1g"] if cpus else []
    began = time.time()
    run("docker", "run", "--detach", "--name", "engine", "--network", "host", *limit, "--volume", f"{ROOT}:/names", "--env", "MEILI_ENV=production", "--env", "MEILI_NO_ANALYTICS=true",
        "--env", f"MEILI_HTTP_ADDR=127.0.0.1:{PORT}", "--env", f"MEILI_MASTER_KEY={KEY}", "--env", f"MEILI_DB_PATH=/names/{data}/data.ms", "--env", f"MEILI_SNAPSHOT_DIR=/names/{data}/snapshots",
        "--env", f"MEILI_DUMP_DIR=/names/{data}/dumps", *more, IMAGE)
    while True:
        try:
            if ask("/health")["status"] == "available":
                break
        except OSError:
            time.sleep(0.05)
        if time.time() - began > 180:
            raise SystemExit(run("docker", "logs", "engine"))
    took = time.time() - began
    of = pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{run('docker', 'inspect', '--format', '{{.Id}}', 'engine')}.scope/cpu.stat")
    used = int(dict(line.split() for line in of.read_text().splitlines())["usage_usec"]) / 1e6
    return took, used


def done(task):
    while (state := ask(f"/tasks/{task}"))["status"] not in ("succeeded", "failed", "canceled"):
        time.sleep(0.5)
    assert state["status"] == "succeeded", state
    return state


def fill(data, documents, **settings):
    up(data)
    ask("/indexes", json.dumps({"uid": INDEX, "primaryKey": CONTRACT["primary_key"]}).encode(), "POST")
    ask(f"/indexes/{INDEX}/settings", json.dumps(CONTRACT["settings"] | settings).encode(), "PATCH")
    for at in range(0, len(documents), 100_000):
        body = "\n".join(json.dumps(document, ensure_ascii=False) for document in documents[at : at + 100_000]).encode()
        last = ask(f"/indexes/{INDEX}/documents", body, "POST", "application/x-ndjson")["taskUid"]
    done(last)
    sizes = ask("/stats?showInternalDatabaseSizes=true")["indexes"][INDEX]
    done(ask("/snapshots", b"", "POST")["taskUid"])
    snapshot = next((ROOT / data / "snapshots").glob("*.snapshot"))
    run("docker", "stop", "engine")
    run("sudo", "chmod", "-R", "a+rwX", str(ROOT))
    unpacked = int(run("du", "-sb", str(ROOT / data / "data.ms")).split()[0])
    print(f"\n{data}: {len(documents):,} names, snapshot {snapshot.stat().st_size / 1e6:.0f} MB, unpacked {unpacked / 1e6:.0f} MB", flush=True)
    inside = sizes.get("internalDatabaseSizes") or {}
    for name, size in sorted(inside.items(), key=lambda one: -one[1] if isinstance(one[1], (int, float)) else 0)[:14]:
        print(f"  {name}: {size / 1e6:.1f} MB" if isinstance(size, (int, float)) else f"  {name}: {size}")
    if not inside:
        print("  ", json.dumps(sizes)[:600])
    return snapshot


def held(quota, *command):
    """The seconds and the CPU of `command` under `quota` of one core."""
    began = time.time()
    out = subprocess.run(["sudo", "systemd-run", "--quiet", "--scope", "-p", f"CPUQuota={quota}%", "bash", "-c", f"time ({' '.join(command)})"], check=True, capture_output=True, text=True).stderr
    parts = dict(line.split() for line in out.splitlines() if line.startswith(("user", "sys")))
    seconds = sum(float(m) * 60 + float(s.rstrip("s")) for m, s in (value.split("m") for value in parts.values()))
    return time.time() - began, seconds


def starts(name, snapshot):
    """Each way of having the index ready, at a half and at a quarter of a core."""
    ready = ROOT / name / "data.ms"
    run("bash", "-c", f"cd {ROOT / name} && tar -cf - data.ms | zstd -q -3 -T0 -f -o {ROOT}/ready.tar.zst")
    print(f"  the opened index packed by zstd: {(ROOT / 'ready.tar.zst').stat().st_size / 1e6:.0f} MB")
    for quota in (50, 25):
        for way in range(2):
            shutil.rmtree(ROOT / "new", ignore_errors=True)
            run("sudo", "rm", "-rf", str(ROOT / "new"))
            (ROOT / "new").mkdir()
            took, used = up("new", "--env", f"MEILI_IMPORT_SNAPSHOT=/names/{snapshot.relative_to(ROOT)}", cpus=quota / 100)
            print(f"  {quota}% of a core, from its snapshot: answers after {took:.1f} s, {used:.1f} s of CPU")
            took, used = up(name, cpus=quota / 100)
            print(f"  {quota}% of a core, from the opened index: answers after {took:.1f} s, {used:.1f} s of CPU")
        run("docker", "rm", "--force", "engine", quiet=True)
        took, used = held(quota, f"gzip -dc {snapshot} > /dev/null")
        print(f"  {quota}% of a core, only unpacking the snapshot (gzip): {took:.1f} s, {used:.1f} s of CPU")
        run("sudo", "rm", "-rf", str(ROOT / "unpacked"))
        (ROOT / "unpacked").mkdir()
        took, used = held(quota, f"zstd -dc {ROOT}/ready.tar.zst | tar -xf - -C {ROOT}/unpacked")
        print(f"  {quota}% of a core, unpacking zstd to the disk: {took:.1f} s, {used:.1f} s of CPU", flush=True)
    del ready


def main():
    ROOT.mkdir(exist_ok=True)
    documents = names()
    print(f"{len(documents):,} names, {sum(len(json.dumps(one, ensure_ascii=False).encode()) for one in documents) / 1e6:.0f} MB as JSON", flush=True)
    now = fill("now", documents)
    starts("now", now)
    fill("no-facet-search", documents, facetSearch=False)
    fill("by-attribute", documents, facetSearch=False, proximityPrecision="byAttribute")
    fill("factories", [one for one in documents if one["kind"] == "factory"])
    fill("roads", [one for one in documents if one["kind"] == "road"])
    without = [name for name in CONTRACT["settings"]["searchableAttributes"] if name != "display_name"]
    fill("no-display-name", documents, searchableAttributes=without)


main()

"""What one question costs the released data API, by route: CPU of the service and of the engine beside it, the wait, the
answer's bytes and the memory held. Files of the nation's size (nation.py), each question asked once and alone, so nothing
answered before helps the next but what the service keeps open. usage: ask.py <nation directory> <edge directory>
[questions a route, 60]"""
import http.client
import http.server
import json
import math
import pathlib
import random
import statistics
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request

NATION = pathlib.Path(sys.argv[1])
EDGE = pathlib.Path(sys.argv[2])
EACH = int(sys.argv[3]) if len(sys.argv) > 3 else 60
ROOT = pathlib.Path(__file__).resolve().parents[2]
BUNDLE = "/etc/ssl/certs/ca-certificates.crt"
API, ENGINE, TASK, KEY = 8080, 7700, 9990, "synthetic-synthetic-synthetic"
# What the containers run under and the memory the task says it has (memory.py sets both).
SLICE, TASK_MIB = "system.slice", 4096
rng = random.Random(7)


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout.strip()


def group(container, name):
    of = pathlib.Path(f"/sys/fs/cgroup/{SLICE}/docker-{run('docker', 'inspect', '--format', '{{.Id}}', container)}.scope") / name
    return dict(line.split() for line in of.read_text().splitlines())


class Task(http.server.BaseHTTPRequestHandler):
    """The task's size as the ECS agent tells it: half a vCPU and its memory."""

    def do_GET(self):
        body = json.dumps({"Limits": {"CPU": 0.5, "Memory": TASK_MIB}} if self.path == "/task" else {}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def engine(path, body=None, method="GET", kind="application/json"):
    asked = urllib.request.Request(f"http://127.0.0.1:{ENGINE}{path}", data=body, method=method, headers={"Authorization": f"Bearer {KEY}", "Content-Type": kind})
    with urllib.request.urlopen(asked, timeout=60) as answer:
        return json.loads(answer.read())


def names(leaves, complexes, parcels):
    """The names the engine holds: complexes, regions, factories and the roads of each 시군구 (409,239 in production)."""
    syllables, trades = "가나다라마바사아자차카타파하거너더러머버서어저처", ["산업", "금속", "정밀", "테크", "화학", "전자", "기계", "식품", "물산", "플라스틱"]
    initial = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"

    def chosung(text):
        return "".join(initial[(ord(c) - 0xAC00) // 588] if 0xAC00 <= ord(c) <= 0xD7A3 else c for c in text if not c.isspace())

    def made(kind, nth, name, display, code, lat, lon, **more):
        return {"id": f"{kind}-{nth}", "name_id": f"{kind}:{nth}", "kind": kind, "name": name, "display_name": display, "aliases": [], "chosung": chosung(name), "sido": code[:2],
                "sigungu": code[:5], "legal_dong_code": code, "place_id": None, "complex_id": None, "_geo": {"lat": lat, "lng": lon}, "register": None, **more}

    out = []
    for nth, one in enumerate(complexes):
        name = "".join(rng.choices(syllables, k=2)) + rng.choice(["일반산업단지", "국가산업단지", "농공단지"])
        out.append(made("complex", nth, name, name, one["code"], one["lat"], one["lon"], complex_id=one["complex_id"]))
    seen = set()
    for leaf in leaves:
        sido, sigungu, dong = f"가상{leaf['i']}도", f"나{leaf['j']}시", f"다{leaf['k']}" + ("동" if leaf["k"] < 8 else "면")
        for code, name, display in ((leaf["code"][:2] + "00000000", sido, sido), (leaf["code"][:5] + "00000", sigungu, f"{sido} {sigungu}"), (leaf["code"][:8] + "00", dong, f"{sido} {sigungu} {dong}"),
                                    (leaf["code"], f"라{leaf['r']}리" if leaf["r"] else dong, f"{sido} {sigungu} {dong}" + (f" 라{leaf['r']}리" if leaf["r"] else ""))):
            if code not in seen:
                seen.add(code)
                out.append(made("region", code, name, display, code, leaf["south"], leaf["west"]))
    for nth in range(178_500):
        name = f"마{nth % 700}" + ("로" if nth % 3 == 0 else "번길")
        leaf = leaves[nth % len(leaves)]
        out.append(made("road", nth, name, f"가상{leaf['i']}도 나{leaf['j']}시 {name}", leaf["code"][:5] + "00000", leaf["south"], leaf["west"]))
    for nth in range(208_000):
        parcel = parcels[nth % len(parcels)]
        name = "".join(rng.choices(syllables, k=rng.choice((2, 3)))) + rng.choice(trades)
        out.append(made("factory", nth, name, f"{name} {parcel['pnu'][:5]}", parcel["pnu"][:10], parcel["lat"], parcel["lon"], place_id=parcel["place_id"]))
    return out


def stand(asked, others, each):
    """The gateway's documents of `asked`, whose building stands on `others` parcels beside it, and of those."""
    folder = EDGE / "documents/v1/parcels"

    def leave(lane, pnu, document):
        path = folder / lane / pnu
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(document, ensure_ascii=False))

    def own(pnu):
        leave("by-pnu", pnu, {"schema_version": "1", "pnu": pnu, "characteristics": {"area_m2": rng.randint(100, 90_000) / 10, "land_category": "공장용지", "use_zone": "일반공업지역", "terrain": "평지", "shape": "사다리형"},
              "official_prices": [{"year": year, "krw_per_m2": 100_000 + year * 13} for year in range(1990, 2027)],
              "transfer_history": [{"moved_on": f"20{n:02}-03-02", "reason_code": "20", "reason": "분할되어 본번에 -1을 부함"} for n in range(12)]})

    for pnu in (parcel["pnu"] for parcel in asked):
        own(pnu)
        if not others:
            continue
        lot = (int(pnu[11:15]) - 1) * 4 + int(pnu[15:])
        beside = [f"{pnu[:11]}{1 + (lot + n) % each // 4:04}{(lot + n) % each % 4:04}" for n in range(1, min(others, each - 1) + 1)]
        for other in beside:
            own(other)
        leave("sub-parcels/by-pnu", pnu, {"pnu": pnu, "sub_parcels": {"on_other_parcels": [{"mgmt_key": f"K{pnu}", "register_kind_name": "총괄표제부", "other_pnu": other, "other_jibun": None} for other in beside],
              "on_other_total": len(beside), "from_other_parcels": [], "from_other_total": 0}})
        leave("register-masters/by-pnu", pnu, {"register_masters": {"records": [{"plot_area_m2": "1600.00"}]}})


def images():
    newest = run("python3", str(ROOT / "scripts/deploy/aws-release-images.py"), "--newest")
    return {line.split()[0]: line.split()[-1] for line in newest.splitlines() if "arm64" in line}


def answers(url, what):
    """Waits until `url` answers 200."""
    for _ in range(120):
        try:
            if urllib.request.urlopen(url, timeout=3).status == 200:
                return
        except OSError:
            time.sleep(1)
    raise SystemExit(f"{what} does not answer")


def engine_up(image, *more):
    """The search engine on a data directory it keeps."""
    kept = NATION / "names"
    kept.mkdir(exist_ok=True)
    run("docker", "run", "--detach", "--name", "engine", "--network", "host", *more, "--volume", f"{kept}:/meili_data", "--env", "MEILI_ENV=production", "--env", "MEILI_NO_ANALYTICS=true",
        "--env", f"MEILI_HTTP_ADDR=127.0.0.1:{ENGINE}", "--env", f"MEILI_MASTER_KEY={KEY}", image)
    answers(f"http://127.0.0.1:{ENGINE}/health", "the search engine")


def index(documents):
    contract = json.loads((ROOT / "platforms/foundation-platform/config/search-index.contract.json").read_text())
    engine("/indexes", json.dumps({"uid": contract["index"], "primaryKey": contract["primary_key"]}).encode(), "POST")
    engine(f"/indexes/{contract['index']}/settings", json.dumps(contract["settings"]).encode(), "PATCH")
    for at in range(0, len(documents), 100_000):
        body = "\n".join(json.dumps(document, ensure_ascii=False) for document in documents[at : at + 100_000]).encode()
        last = engine(f"/indexes/{contract['index']}/documents", body, "POST", "application/x-ndjson")["taskUid"]
    while engine(f"/tasks/{last}")["status"] not in ("succeeded", "failed", "canceled"):
        time.sleep(2)
    failed = engine("/tasks?statuses=failed")["results"]
    assert not failed, failed[0]["error"]
    print(f"{len(documents):,} names", flush=True)
    (NATION / "search.key").write_text(KEY)
    (NATION / "said-names.json").write_text(json.dumps({"names": {}}))


def api_up(image, *more, **settings):
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", TASK), Task).serve_forever, daemon=True).start()
    run("sudo", "chmod", "-R", "a+rwX", str(NATION))
    settings = {"FOUNDATION_PLATFORM_DATA_API_LISTEN": f"127.0.0.1:{API}", "FOUNDATION_PLATFORM_DATA_API_SEARCH_URL": f"http://127.0.0.1:{ENGINE}", "FOUNDATION_PLATFORM_DATA_API_SERVING_DIR": "/srv/data-api",
                "FOUNDATION_PLATFORM_DATA_API_RELEASE": "bench", "FOUNDATION_PLATFORM_DATA_API_DOCUMENTS_URL": "https://edge.bench.test", "ECS_CONTAINER_METADATA_URI_V4": f"http://127.0.0.1:{TASK}", **settings}
    run("docker", "run", "--detach", "--name", "api", "--network", "host", *more, "--volume", f"{NATION}:/srv/data-api", "--volume", f"{BUNDLE}:{BUNDLE}:ro",
        *(word for key, value in settings.items() for word in ("--env", f"{key}={value}")), image, "foundation-data-api")
    answers(f"http://127.0.0.1:{API}/v1/regions", "the data API")
    print(subprocess.run(["docker", "logs", "api"], check=False, capture_output=True, text=True).stdout[-1500:], flush=True)


def questions(leaves, complexes, parcels, ended, sites):
    """route -> its questions, each a new one."""
    some = lambda rows: rng.sample(rows, min(EACH + 5, len(rows)))
    q = lambda text: urllib.parse.quote(text)
    lots = [(p, f"라{int(p['pnu'][8:10]) - 20}리" if p["pnu"][8:10] != "00" else f"다{int(p['pnu'][5:8]) - 101}동", f"{int(p['pnu'][11:15])}" + (f"-{int(p['pnu'][15:])}" if int(p["pnu"][15:]) else "")) for p in some(parcels)]
    towns = [leaf["code"] for leaf in leaves]
    myeon = sorted({code[:8] + "00" for code in towns if code[8:] != "00"})
    old = [code[:2] + "9" + code[3:] for code in towns]
    out = {
        "GET /healthz": ["/healthz"] * EACH,
        "/v1/queryables": ["/v1/queryables"] * EACH,
        "/v1/regions (시·도)": ["/v1/regions"] * EACH,
        "/v1/regions?parent (시·군·구 안)": [f"/v1/regions?parent={leaf['sigungu']}" for leaf in some(leaves)],
        "/v1/regions:lookup 코드 하나": [f"/v1/regions:lookup?codes={code}" for code in some(old)],
        "/v1/regions:lookup 코드 200개": [f"/v1/regions:lookup?codes={','.join(rng.sample(towns, 200))}" for _ in range(EACH)],
        "/v1/places/{id} 선 필지": [f"/v1/places/{p['place_id']}" for p in some(parcels)],
        "/v1/places/{id} 끝난 필지": [f"/v1/places/{p['place_id']}" for p in some(ended)],
        "/v1/places:lookup 지금 번호": [f"/v1/places:lookup?pnu={p['pnu']}" for p in some(parcels)],
        "/v1/places:lookup 옛 번호": [f"/v1/places:lookup?pnu={p['pnu'][:2]}9{p['pnu'][3:]}" for p in some(parcels)],
        "/v1/places/{id}/nearby": [f"/v1/places/{p['place_id']}/nearby" for p in some(parcels)],
        "/v1/places/{id}/nearby 거리 정함": [f"/v1/places/{p['place_id']}/nearby?store_reach_m={rng.randint(200, 3000)}" for p in some(parcels)],
        **{f"/v1/places/{{id}}/building-sites {name}": [f"/v1/places/{p['place_id']}/building-sites" for p in held] for name, held in sites.items()},
        "/v1/industries": ["/v1/industries"] * EACH,
        "/v1/industries/regions 시·군·구": ["/v1/industries/regions?level=sigungu"] * len(some(leaves)),
        "/v1/industries/regions 읍·면·동": [f"/v1/industries/regions?level=dong&under={leaf['code'][:5]}" for leaf in some(leaves)],
        "/v1/factories/points (전국 점)": ["/v1/factories/points"] * min(EACH, 20),
        "/v1/search 이름 두 글자": [f"/v1/search?q={q(''.join(rng.choices('가나다라마바사아자차카타파하', k=2)))}" for _ in range(EACH)],
        "/v1/search 회사 이름": [f"/v1/search?q={q(''.join(rng.choices('가나다라마바사아자차카타파하', k=3)) + '금속')}&lat=36.1&lon=127.5" for _ in range(EACH)],
        "/v1/search 동과 지번": [f"/v1/search?q={q(f'{dong} {lot}')}" for _, dong, lot in lots],
        "/v1/search 시·군과 동과 지번": [f"/v1/search?q={q(f'나{(int(p["pnu"][2:5]) - 110) // 10}시 {dong} {lot}')}" for p, dong, lot in lots],
        "/v1/search 도로명과 건물 번호": [f"/v1/search?q={q(f'마{rng.randrange(700) // 3 * 3}로 {rng.randint(1, 240)}')}" for _ in range(EACH)],
    }
    for kind in ("land", "commercial", "factory"):
        out[f"/v1/deals {kind} 동 하나"] = [f"/v1/deals?kind={kind}&legal_dong_code={code}" for code in some(towns)]
        out[f"/v1/deals {kind} 읍·면"] = [f"/v1/deals?kind={kind}&legal_dong_code={code}" for code in some(myeon)]
        out[f"/v1/deals {kind} 단지"] = [f"/v1/deals?kind={kind}&complex_ids={one['complex_id']}" for one in some(complexes)]
        for level in ("sigungu", "legal_dong"):
            out[f"/v1/deals/regions {kind} {level}"] = [f"/v1/deals/regions?kind={kind}&level={level}"] * min(EACH, 12)
    out["/v1/deals land 읍·면, 용도지역"] = [f"/v1/deals?kind=land&legal_dong_code={code}&zone=industrial" for code in some(myeon)]
    out["/v1/deals land 읍·면, 한 해"] = [f"/v1/deals?kind=land&legal_dong_code={code}&year=2020" for code in some(myeon)]
    cells = sorted({(int((p["lon"] + 180) / 360 * 16384), int((1 - math.asinh(math.tan(math.radians(p["lat"]))) / math.pi) / 2 * 16384)) for p in parcels})
    out["/v1/deals/cells/14/x/y"] = [f"/v1/deals/cells/14/{x}/{y}" for x, y in some(cells)]
    return out


def main():
    read = lambda name: json.loads((NATION / f"ask-{name}.json").read_text())
    leaves, complexes, parcels, ended = read("leaves"), read("complexes"), read("parcels"), read("ended")
    # Parcels with a building of their own land alone, on four parcels and on sixty-one.
    sites = {}
    for at, (name, others, some) in enumerate((("땅 하나", 0, EACH + 5), ("땅 넷", 3, EACH + 5), ("땅 예순하나", 60, 25))):
        sites[name] = parcels[at * 100 : at * 100 + some]
        stand(sites[name], others, read("shape")["each"])
    held = images()
    engine_up(next(digest for name, digest in held.items() if "meilisearch" in name), "--cpuset-cpus", "1-3")
    index(names(leaves, complexes, parcels))
    api_up(held["code-location"], "--cpuset-cpus", "0")
    kept = http.client.HTTPConnection("127.0.0.1", API, timeout=30)

    def ask(path):
        began = time.perf_counter()
        kept.request("GET", path, headers={"Accept-Encoding": "identity"})
        answer = kept.getresponse()
        size = len(answer.read())
        return answer.status, (time.perf_counter() - began) * 1000, size

    used = lambda: [int(group(name, "cpu.stat")["usage_usec"]) / 1000 for name in ("api", "engine")]
    before = used()
    time.sleep(8)
    idle = [(after - was) / 8000 for after, was in zip(used(), before, strict=True)]
    print(f"idle: api {idle[0] * 100:.2f}% of one core, engine {idle[1] * 100:.2f}%", flush=True)
    rows = []
    for route, urls in questions(leaves, complexes, parcels, ended, sites).items():
        for path in urls[:5]:
            ask(path)
        # An address asked every time is asked again; one of many is asked once.
        urls = urls[5:] if len(set(urls)) > 1 else urls
        before, began = used(), time.time()
        answers = [ask(path) for path in urls]
        took = (time.time() - began) * 1000
        cpu = [(after - was - share * took) / len(urls) for after, was, share in zip(used(), before, idle, strict=True)]
        wait = sorted(ms for _, ms, _ in answers)
        held = int(group("api", "memory.stat")["anon"]) / 1048576
        rows.append({"route": route, "asked": len(urls), "status": sorted({status for status, _, _ in answers}), "api_ms": round(cpu[0], 2), "engine_ms": round(cpu[1], 2), "wait_p50": round(statistics.median(wait), 1),
                     "wait_p95": round(wait[int(len(wait) * 0.95)], 1), "bytes": round(statistics.median(size for _, _, size in answers)), "anon_mb": round(held)})
        print(json.dumps(rows[-1], ensure_ascii=False), flush=True)
    print("| 길 | 물음 | 답 | 서비스 CPU ms | 엔진 CPU ms | 기다림 p50/p95 ms | 바이트 |\n|---|---|---|---|---|---|---|")
    for row in sorted(rows, key=lambda row: -(row["api_ms"] + row["engine_ms"])):
        print(f"| {row['route']} | {row['asked']} | {row['status']} | {row['api_ms']} | {row['engine_ms']} | {row['wait_p50']}/{row['wait_p95']} | {row['bytes']:,} |")


if __name__ == "__main__":
    main()

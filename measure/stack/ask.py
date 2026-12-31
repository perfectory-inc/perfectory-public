"""What one question costs each of our containers: every read of the listing and the member service and every screen of the web,
asked one at a time on the released images. CPU is each container's own (cgroup cpu.stat) less what it uses when nobody asks;
statements are the database's own count by the service's login. The first five of each are told apart from the forty after them."""
import http.client
import json
import os
import pathlib
import random
import re
import statistics
import subprocess
import sys
import time
import urllib.parse

OUT = pathlib.Path(os.environ["MEASURED"])
WEB, LISTING, MEMBER = "gongzzang-web", "listing-api", "member-api"
ALL = [WEB, LISTING, MEMBER, "db", "zitadel", "login", "identity-api", "foundation-api", "console"]
LOGINS = {"gongzzang_web": "웹", "foundation_listing": "매물", "foundation_member": "회원"}
rng = random.Random(3)


def run(*args, check=True, **more):
    done = subprocess.run(args, capture_output=True, text=True, **more)
    if check and done.returncode:
        raise SystemExit(f"{args[:7]}: {done.stderr[-1500:]}")
    return done.stdout.strip()


IDS = {name: run("docker", "inspect", "--format", "{{.Id}}", f"e2e-{name}-1") for name in ALL}
GROUPS = {name: pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{each}.scope") for name, each in IDS.items()}
ADDRESS = {name: run("docker", "inspect", "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", f"e2e-{name}-1").split()[0]
           for name in (WEB, LISTING, MEMBER)}


def cpu(name):
    return int(re.search(r"usage_usec (\d+)", (GROUPS[name] / "cpu.stat").read_text())[1]) / 1000


def held(name):
    stat = dict(line.split() for line in (GROUPS[name] / "memory.stat").read_text().splitlines())
    return int(stat["anon"]) / 1e6


def sql(text, database="postgres"):
    return run("docker", "exec", "-i", "e2e-db-1", "psql", "--no-psqlrc", "-v", "ON_ERROR_STOP=1", "-At", "-U", os.environ["DB_ADMIN"], "-d", database, input=text)


def statements():
    told = sql("SELECT r.rolname, sum(calls)::bigint FROM pg_stat_statements s JOIN pg_roles r ON r.oid = s.userid GROUP BY 1")
    return {name: int(count) for name, count in (line.split("|") for line in told.splitlines())}


cookies = {who: "; ".join(f"{each['name']}={each['value']}" for each in kept if os.environ["WEB_HOST"].endswith(each["domain"].lstrip(".")))
           for who, kept in json.loads(pathlib.Path(os.environ["COOKIES"]).read_text()).items()}
lines = {}


def ask(service, path, who=None, method="GET", body=None, more=None):
    """One request on a kept connection, as the tunnel and the web hold theirs."""
    at = lines.setdefault(service, http.client.HTTPConnection(ADDRESS[service], 3000 if service == WEB else 8080, timeout=30))
    headers = {"Host": os.environ["WEB_HOST"], "X-Forwarded-Proto": "https", "Accept": "application/json",
               "X-Forwarded-For": f"198.18.{rng.randrange(256)}.{rng.randrange(1, 255)}"} | (more or {})
    if who:
        headers["Cookie"] = cookies[who]
    if method != "GET":
        headers |= {"Origin": f"https://{os.environ['WEB_HOST']}", "Content-Type": "application/json", "Idempotency-Key": f"00000000-0000-4000-8000-{rng.randrange(16**12):012x}"}
    for again in (True, False):
        began = time.perf_counter()
        try:
            at.request(method, path, body=json.dumps(body) if body is not None else None, headers=headers)
            answer = at.getresponse()
            text = answer.read()
            return answer.status, text, (time.perf_counter() - began) * 1000, answer
        except (http.client.HTTPException, OSError):
            # The web closes a connection nobody asked on for five seconds; the next question opens it again.
            at.close()
            if not again:
                raise


def relay(path, who="seller", **more):
    status, text, _, _ = ask(WEB, f"/api/platform/v1{path}", who, **more)
    if status >= 400:
        raise SystemExit(f"{more.get('method', 'GET')} {path}: {status} {text[:300]}")
    return json.loads(text) if text else None


alone = sys.argv[1:] == ["idle"]
print("== nobody asks, " + ("of an empty country" if alone else "with the ten thousand listings"), flush=True)
WATCHED = 120
# Every loop has gone round once since the seeds were laid: the first round after them is not what rest is.
time.sleep(0 if alone else 90)
sql("SELECT pg_stat_statements_reset()")
before = {name: cpu(name) for name in ALL}
at = time.monotonic()
time.sleep(WATCHED)
watched = time.monotonic() - at
idle = {name: (cpu(name) - before[name]) / watched for name in ALL}  # ms of CPU a second
for name in ALL:
    print(f"{name}: {idle[name] * 60 / 1000:.3f} s of CPU a minute, {held(name):.0f} MB", flush=True)
print(sql("""SELECT r.rolname, s.calls, round(s.total_exec_time::numeric, 1) AS ms, round((s.total_exec_time / s.calls)::numeric, 2) AS each, left(regexp_replace(s.query, '\\s+', ' ', 'g'), 160)
             FROM pg_stat_statements s JOIN pg_roles r ON r.oid = s.userid ORDER BY s.total_exec_time DESC LIMIT 14"""), flush=True)
if alone:
    raise SystemExit
# What each check of health costs, asked as Docker and ECS ask it.
health = json.loads((pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/config/aws-platform.contract.json").read_text())["ecs"]["health_checks"]
for name, command in health.items():
    if name not in GROUPS:
        continue
    started, at = cpu(name), time.monotonic()
    for _ in range(6):
        run("docker", "exec", f"e2e-{name}-1", *command[1:])
    used = cpu(name) - started - idle[name] * (time.monotonic() - at)
    print(f"health check of {name}: {used / 6:.1f} ms of CPU each", flush=True)

# What the signed-in member has: forty listings (listings.sql), thirty bookmarks, a conversation of 120 messages.
numbered = [f"00000000-0000-7000-a000-{n:012x}" for n in range(41, 10001)]
own = [f"00000000-0000-7000-a000-{n:012x}" for n in range(1, 41)]
for listing in numbered[:30]:
    relay(f"/me/interests/listing/{listing}", method="PUT")
talk = relay("/me/conversations")["items"][0]["conversation_id"]
for n in range(100):
    relay(f"/me/conversations/{talk}/messages", "seller" if n % 2 else "buyer", method="POST", body={"text": f"합성 글 {n} " + "가나다라 " * 12})
memberships = relay("/me/memberships")
print("memberships", json.dumps(memberships, ensure_ascii=False)[:300])
organization = "00000000-0000-7000-8000-000000000003"


def town():
    lon, lat = 126.6 + rng.random() * 2.7, 34.9 + rng.random() * 2.9
    return lon, lat


def box(size=0.15):
    lon, lat = town()
    return f"{lon:.5f},{lat:.5f},{lon + size:.5f},{lat + size:.5f}"


def tile(z):
    import math
    lon, lat = town()
    across = 1 << z
    return f"{z}/{int((lon + 180) / 360 * across)}/{int((1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2 * across)}"


def filtered():
    """What the screens send (lib/listings/filters.ts): CQL2 as JSON."""
    among = lambda name, *values: {"op": "in", "args": [{"property": name}, list(values)]}
    kept = rng.choice([[among("category", "factory", "warehouse"), among("deal_type", "sale")], [among("category", "land")],
                       [among("category", "factory"), among("deal_type", "lease")]])
    if rng.random() < 0.5:
        kept = [*kept, {"op": "<=", "args": [{"property": "sale_price_krw"}, rng.randrange(10, 90) * 100_000_000]}]
    return urllib.parse.quote(json.dumps(kept[0] if len(kept) == 1 else {"op": "and", "args": kept}))


pick = lambda of: of[rng.randrange(len(of))]
first = json.loads(ask(LISTING, "/v1/listings")[1])
token = next((value for key, value in first.items() if "token" in key and value), None)
R = "/api/platform/v1"
QUESTIONS = [
    # The listing service, as the front door asks it for a guest.
    ("매물 목록 (모두)", LISTING, None, lambda: "/v1/listings"),
    ("매물 목록 (지도 화면 안)", LISTING, None, lambda: f"/v1/listings?bbox={box()}"),
    ("매물 목록 (필터)", LISTING, None, lambda: f"/v1/listings?filter={filtered()}"),
    ("매물 목록 (싼 순)", LISTING, None, lambda: f"/v1/listings?sort=price_asc&bbox={box(0.5)}"),
    ("매물 목록 (다음 쪽)", LISTING, None, lambda: f"/v1/listings?page_token={urllib.parse.quote(token or '')}"),
    ("매물 목록 (필지 하나)", LISTING, None, lambda: f"/v1/listings?pnu=99999{rng.randrange(400):05d}1{rng.randrange(9000):04d}0000"),
    ("매물 수 (지도 화면 안)", LISTING, None, lambda: f"/v1/listings/count?bbox={box()}"),
    ("매물 수 (필터)", LISTING, None, lambda: f"/v1/listings/count?filter={filtered()}"),
    ("산업단지별 매물 수", LISTING, None, lambda: "/v1/listings/complex-counts"),
    ("산업단지별 매물 수 (필터)", LISTING, None, lambda: f"/v1/listings/complex-counts?filter={filtered()}"),
    ("매물 지도 조각 z6", LISTING, None, lambda: f"/v1/listings/tiles/{tile(6)}"),
    ("매물 지도 조각 z9", LISTING, None, lambda: f"/v1/listings/tiles/{tile(9)}"),
    ("매물 지도 조각 z12", LISTING, None, lambda: f"/v1/listings/tiles/{tile(12)}"),
    ("매물 지도 조각 z15", LISTING, None, lambda: f"/v1/listings/tiles/{tile(15)}"),
    ("매물 지도 조각 z9 (필터)", LISTING, None, lambda: f"/v1/listings/tiles/{tile(9)}?filter={filtered()}"),
    ("매물 하나", LISTING, None, lambda: f"/v1/listings/{pick(numbered)}"),
    ("매물 서비스 상태", LISTING, None, lambda: "/healthz"),
    ("회원 서비스 상태", MEMBER, None, lambda: "/healthz"),
    ("약관", MEMBER, None, lambda: "/v1/terms"),
    ("약관 판 모두", MEMBER, None, lambda: "/v1/terms/versions"),
    # The same through the web, as a signed-in member's screens ask.
    ("웹 → 매물 목록 (지도 화면 안)", WEB, "seller", lambda: f"{R}/listings?bbox={box()}"),
    ("웹 → 매물 목록 (손님)", WEB, None, lambda: f"{R}/listings?bbox={box()}"),
    ("웹 → 매물 수", WEB, "seller", lambda: f"{R}/listings/count?bbox={box()}"),
    ("웹 → 산업단지별 매물 수", WEB, "seller", lambda: f"{R}/listings/complex-counts"),
    ("웹 → 매물 지도 조각 z9", WEB, "seller", lambda: f"{R}/listings/tiles/{tile(9)}"),
    ("웹 → 매물 하나", WEB, "seller", lambda: f"{R}/listings/{pick(numbered)}"),
    ("웹 → 내 매물", WEB, "seller", lambda: f"{R}/listings?view=mine"),
    ("웹 → 우리 사업장 매물", WEB, "seller", lambda: f"{R}/listings?view=organization"),
    ("웹 → 내 매물 하나", WEB, "seller", lambda: f"{R}/listings/{pick(own)}?view=mine"),
    ("웹 → 사업장 매물 수", WEB, "seller", lambda: f"{R}/organizations/{organization}/listing-counts"),
    ("웹 → 올리기 제한", WEB, "seller", lambda: f"{R}/organizations/{organization}/posting-restriction"),
    ("웹 → 나", WEB, "seller", lambda: f"{R}/me"),
    ("웹 → 내 번호", WEB, "seller", lambda: f"{R}/me/id"),
    ("웹 → 내 별명", WEB, "seller", lambda: f"{R}/me/alias"),
    ("웹 → 내 자격", WEB, "seller", lambda: f"{R}/me/standing"),
    ("웹 → 내 소속", WEB, "seller", lambda: f"{R}/me/memberships"),
    ("웹 → 내 신청", WEB, "seller", lambda: f"{R}/me/claims"),
    ("웹 → 내 동의", WEB, "seller", lambda: f"{R}/me/consents"),
    ("웹 → 찜", WEB, "seller", lambda: f"{R}/me/interests?target_kind=listing"),
    ("웹 → 알림", WEB, "seller", lambda: f"{R}/me/notifications"),
    ("웹 → 안 읽은 알림 수", WEB, "seller", lambda: f"{R}/me/notifications/unread"),
    ("웹 → 대화 목록", WEB, "seller", lambda: f"{R}/me/conversations"),
    ("웹 → 대화 하나", WEB, "seller", lambda: f"{R}/me/conversations/{talk}"),
    ("웹 → 대화의 글", WEB, "seller", lambda: f"{R}/me/conversations/{talk}/messages"),
    ("웹 → 대화 안에서 찾기", WEB, "seller", lambda: f"{R}/me/conversations/{talk}/messages/search?q={urllib.parse.quote('합성')}"),
    ("웹 → 자주 쓰는 글", WEB, "seller", lambda: f"{R}/me/saved-replies"),
    ("웹 → 내 의뢰", WEB, "seller", lambda: f"{R}/me/deal-requests"),
    ("웹 → 사업장 사람들", WEB, "seller", lambda: f"{R}/organizations/{organization}/members"),
    ("웹 → 사업장 알림글", WEB, "seller", lambda: f"{R}/organizations/{organization}/notice"),
    # The screens, as a browser opens them first (the page) and as the site turns to them (its data alone).
    ("화면: 첫 화면 (손님)", WEB, None, lambda: "/"),
    ("화면: 매물 찾기 (손님)", WEB, None, lambda: "/listings"),
    ("화면: 매물 찾기 (손님, 압축 없이)", WEB, None, lambda: "/listings"),
    ("화면: 매물 하나 (손님)", WEB, None, lambda: f"/listings/{pick(numbered)}"),
    ("화면: 로그인", WEB, None, lambda: "/login"),
    ("화면: 매물 찾기", WEB, "seller", lambda: "/listings"),
    ("화면: 매물 하나", WEB, "seller", lambda: f"/listings/{pick(numbered)}"),
    ("화면: 매물 올리기", WEB, "seller", lambda: "/listings/new"),
    ("화면: 내 정보", WEB, "seller", lambda: "/me"),
    ("화면: 내 매물", WEB, "seller", lambda: "/me/listings"),
    ("화면: 내 매물 하나", WEB, "seller", lambda: f"/me/listings/{pick(own)}"),
    ("화면: 찜", WEB, "seller", lambda: "/me/bookmarks"),
    ("화면: 연락", WEB, "seller", lambda: "/me/contact"),
    ("화면: 대화", WEB, "seller", lambda: f"/me/contact/{talk}"),
    ("화면: 알림", WEB, "seller", lambda: "/me/notifications"),
    ("화면: 사업장", WEB, "seller", lambda: "/me/business"),
    ("화면: 사업장 하나", WEB, "seller", lambda: f"/me/business/{organization}"),
    ("화면: 도움말", WEB, "seller", lambda: "/me/help"),
    ("화면: 약관", WEB, "seller", lambda: "/me/terms"),
    ("화면: robots.txt (상태 확인)", WEB, None, lambda: "/robots.txt"),
]


def many(label, service, who, make, count):
    asked = [make() for _ in range(count)]
    counted, started, at = statements(), {name: cpu(name) for name in ALL}, time.monotonic()
    waits, sizes, answers = [], [], {}
    more = {"Accept": "text/html", "Sec-Fetch-Dest": "document"} if label.startswith("화면") else {}
    # The front door asks for a compressed answer whoever asks it.
    if "압축 없이" not in label:
        more |= {"Accept-Encoding": "gzip, br"}
    for path in asked:
        status, text, wait, _ = ask(service, path, who, more=more)
        answers[status] = answers.get(status, 0) + 1
        waits.append(wait)
        sizes.append(len(text))
        # A person's reads are counted, 1,200 a minute.
        time.sleep(max(0, 0.055 - wait / 1000))
    took = time.monotonic() - at
    used = {name: max(0, (cpu(name) - started[name] - idle[name] * took) / count) for name in ALL}
    after = statements()
    return {"label": label, "answers": answers, "ms": used, "wait": statistics.median(waits), "slow": sorted(waits)[int(count * 0.95)], "bytes": statistics.median(sizes),
            "statements": {told: round((after.get(login, 0) - counted.get(login, 0)) / count, 1) for login, told in LOGINS.items()}}


print("\n== each question, first five", flush=True)
cold = {label: many(label, service, who, make, 5) for label, service, who, make in QUESTIONS}
print("== each question, forty after them", flush=True)
rows = []
for label, service, who, make in QUESTIONS:
    row = many(label, service, who, make, 40)
    row["cold"] = cold[label]["ms"]
    rows.append(row)
    print(json.dumps(row, ensure_ascii=False), flush=True)
(OUT / "rows.json").write_text(json.dumps(rows, ensure_ascii=False))
print("\n| 길 | 답 | 웹 ms | 매물 ms | 회원 ms | DB ms | 우리 서비스 합 ms | 처음 다섯 합 ms | DB 물음 (웹/매물/회원) | 기다림 가운데/95% ms | KB |\n|---|---|---|---|---|---|---|---|---|---|---|")
for row in rows:
    ms, ours = row["ms"], sum(row["ms"][name] for name in (WEB, LISTING, MEMBER))
    print(f"| {row['label']} | {' '.join(f'{status}×{count}' for status, count in row['answers'].items())} | {ms[WEB]:.1f} | {ms[LISTING]:.1f} | {ms[MEMBER]:.1f} | {ms['db']:.1f} | {ours:.1f} "
          f"| {sum(row['cold'][name] for name in (WEB, LISTING, MEMBER)):.1f} | {'/'.join(str(each) for each in row['statements'].values())} | {row['wait']:.1f}/{row['slow']:.1f} | {row['bytes'] / 1000:.1f} |")
print("\nmemory after: " + ", ".join(f"{name} {held(name):.0f} MB" for name in ALL))
# What an open screen costs while its person only looks: twenty of them listen for news.
import socket  # noqa: E402
streams = []
for n in range(20):
    line = socket.create_connection((ADDRESS[WEB], 3000))
    line.sendall((f"GET {R}/me/stream HTTP/1.1\r\nHost: {os.environ['WEB_HOST']}\r\nX-Forwarded-Proto: https\r\nAccept: text/event-stream\r\nCookie: {cookies['seller' if n % 2 else 'buyer']}\r\n\r\n").encode())
    streams.append(line)
time.sleep(5)
opened = [line.recv(200)[:15].decode() for line in streams]
started, at = {name: cpu(name) for name in ALL}, time.monotonic()
time.sleep(60)
took = time.monotonic() - at
print(f"\ntwenty open streams ({sorted(set(opened))}): " + ", ".join(f"{name} {(cpu(name) - started[name] - idle[name] * took) / 20 / took * 60:.1f} ms a minute each" for name in (WEB, MEMBER, "db")), flush=True)
for line in streams:
    line.close()
(OUT / "groups.json").write_text(json.dumps({"groups": {name: str(path) for name, path in GROUPS.items()}, "idle": idle, "listings": numbered[:200], "own": own, "talk": talk}))
# What each service's statements cost the database, the dearest first.
print(sql("""SELECT r.rolname, s.calls, round((s.total_exec_time / s.calls)::numeric, 2) AS ms, left(regexp_replace(s.query, '\\s+', ' ', 'g'), 150)
             FROM pg_stat_statements s JOIN pg_roles r ON r.oid = s.userid WHERE r.rolname IN ('gongzzang_web', 'foundation_listing', 'foundation_member') AND calls >= 5
             ORDER BY s.total_exec_time / s.calls DESC LIMIT 25"""))

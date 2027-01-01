"""What the listing service's writes cost, what each of its connections holds in the database, what a crowd of people who look
and people who change does to it at production's sizes, and what two copies of it do when they change one listing at once.
Everything is synthetic and the questions go straight to each copy. CPU is a container's own (cgroup) less what it uses at rest."""
import base64
import collections
import hashlib
import http.client
import json
import math
import os
import pathlib
import random
import re
import ssl
import statistics
import subprocess
import sys
import threading
import time
import traceback
import urllib.parse
import urllib.request

rng = random.Random(8)
DB, MEMBER, COPIES = "db-1", "member-api-1", ["listing-api-1", "listing-api-2"]
ALL = [*COPIES, MEMBER, DB]
LOGIN = "foundation_listing"
# Production's sizes at the runner's speed, whose core does about twice what production's does (measure/stack).
SPEED = 2
SIZES = {**{copy: (0.25 / SPEED, "512m") for copy in COPIES}, DB: (2 / SPEED, "2g")}


def run(*args, check=True, **more):
    done = subprocess.run(args, capture_output=True, text=True, **more)
    if check and done.returncode:
        raise RuntimeError(f"{args[:7]}: {done.stderr[-1500:]}")
    return done.stdout.strip()


def named(name):
    return f"e2e-{name}"


def group_of(name):
    return pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{run('docker', 'inspect', '--format', '{{.Id}}', named(name))}.scope")


def address_of(name):
    return run("docker", "inspect", "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", named(name)).split()[0]


GROUPS = {name: group_of(name) for name in ALL}
ADDRESS = {copy: address_of(copy) for copy in COPIES}


def cpu(name):
    return int(re.search(r"usage_usec (\d+)", (GROUPS[name] / "cpu.stat").read_text())[1]) / 1000


def throttled(name):
    return int(re.search(r"throttled_usec (\d+)", (GROUPS[name] / "cpu.stat").read_text())[1]) / 1000


def anon_of(name):
    return int(re.search(r"^anon (\d+)", (GROUPS[name] / "memory.stat").read_text(), re.M)[1]) / 1e6


def sql(text, database="foundation"):
    return run("docker", "exec", "-i", named(DB), "psql", "--no-psqlrc", "-q", "-v", "ON_ERROR_STOP=1", "-At", "-U", os.environ["DB_ADMIN"], "-d", database, input=text)


def counts(text):
    """`text` where pg_stat_statements is."""
    return sql(text, "postgres")


def deadlocks():
    return int(sql("SELECT sum(deadlocks) FROM pg_stat_database"))


# ---- who asks: the web keeps each member's sign-in token in its own database.
def claims(token):
    payload = token.split(".")[1]
    return json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))


JARS = [[each for each in held if os.environ["WEB_HOST"].endswith(each["domain"].lstrip("."))]
        for who, held in json.loads(pathlib.Path(os.environ["COOKIES"]).read_text()).items() if who != "staff"]


def tokens_now():
    """The two members' tokens, each from the session its own cookie opens."""
    ids = ",".join(f"'{hashlib.sha256(each['value'].encode()).hexdigest()}'" for jar in JARS for each in jar)
    return {claims(token)["sub"]: token for token in sql(f"SELECT held->>'accessToken' FROM open_session WHERE id IN ({ids})", os.environ["GONGZZANG_DB"]).splitlines()}


tokens = tokens_now()
assert len(tokens) == 2, len(tokens)
SELLER = "00000000-0000-7000-8000-000000000001"
people = dict(line.split("|") for line in sql("SELECT member_id, zitadel_sub FROM member.member WHERE zitadel_sub IN (" + ",".join(f"'{each}'" for each in tokens) + ")").splitlines())
BUSINESS, OFFICE = "00000000-0000-7000-8000-000000000003", "00000000-0000-7000-8000-000000000004"  # e2e/seed.sql
placed = dict(line.split("|") for line in sql("SELECT member_id, organization_id FROM member.membership WHERE active").splitlines())
# The second run on one stack finds its broker in the office the first put them in.
BROKER = next(member for member in people if placed.get(member, OFFICE) == OFFICE)
TOKENS = {member: tokens[subject] for member, subject in people.items()}
sql(f"""INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through) VALUES ('{OFFICE}', '{BROKER}', 1, 'representative', true, 'staff') ON CONFLICT DO NOTHING;""")

ENDS = {member: claims(token)["exp"] for member, token in TOKENS.items()}
WEB = run("docker", "inspect", "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", named("gongzzang-web-1")).split()[0]
renewing = threading.Lock()


def fresh(left=60):
    """A token lives five minutes. The web renews one with under a minute left when its member asks for anything, so we ask as they do."""
    with renewing:
        if min(ENDS.values()) - time.time() > left:
            return
        for cookie in ("; ".join(f"{each['name']}={each['value']}" for each in jar) for jar in JARS):
            with urllib.request.urlopen(urllib.request.Request(f"http://{WEB}:3000/api/platform/v1/me/memberships", headers={
                    "Host": os.environ["WEB_HOST"], "X-Forwarded-Proto": "https", "X-Forwarded-For": "198.18.0.9", "Accept": "application/json", "Cookie": cookie}), timeout=30) as answer:
                answer.read()
        now = tokens_now()
        TOKENS.update({member: now[subject] for member, subject in people.items()})
        ENDS.update({member: claims(token)["exp"] for member, token in TOKENS.items()})


kept = threading.local()


def ask(copy, path, who=None, method="GET", body=None, more=None):
    """One request on this thread's kept connection to `copy`: the status, the wait in ms and the answer's headers."""
    lines = kept.__dict__.setdefault("lines", {})
    at = lines.get(copy) or lines.setdefault(copy, http.client.HTTPConnection(ADDRESS[copy], 8080, timeout=60))
    headers = {"Host": os.environ["API_HOST"], "Accept": "application/json", "Accept-Encoding": "gzip, br"} | (more or {})
    if who:
        if ENDS[who] - time.time() < 15:
            fresh(15)
        headers["Authorization"] = "Bearer " + TOKENS[who]
    if body is not None:
        headers["Content-Type"] = "application/json"
    began = time.perf_counter()
    try:
        at.request(method, path, body=json.dumps(body) if body is not None else None, headers=headers)
        answer = at.getresponse()
        text = answer.read()
        ended = Answer(answer.status, (time.perf_counter() - began) * 1000, text, answer)
    except (http.client.HTTPException, OSError) as error:
        at.close()
        ended = Answer(0, (time.perf_counter() - began) * 1000, repr(error).encode(), None)
    return ended


class Answer:
    def __init__(self, status, wait, text, answer):
        self.status, self.wait, self.text = status, wait, text
        self.tag = answer and answer.getheader("ETag", "").removeprefix("W/")
        self.location = answer and answer.getheader("Location", "")


def well(answer, what):
    if answer.status >= 400 or not answer.status:
        raise RuntimeError(f"{what}: {answer.status} {answer.text[:400]}")
    return answer


# ---- what they ask.
numbered = [f"00000000-0000-7000-a000-{n:012x}" for n in range(41, 10001)]
own = [f"00000000-0000-7000-a000-{n:012x}" for n in range(1, 41)]


def town(among=rng):
    return 126.6 + among.random() * 2.7, 34.9 + among.random() * 2.9


def box(size=0.15, among=rng):
    lon, lat = town(among)
    return f"{lon:.5f},{lat:.5f},{lon + size:.5f},{lat + size:.5f}"


def tile(z, among=rng):
    lon, lat = town(among)
    across = 1 << z
    return z, int((lon + 180) / 360 * across), int((1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2 * across)


def filtered(among=rng):
    of = lambda name, *values: {"op": "in", "args": [{"property": name}, list(values)]}
    asked = among.choice([[of("category", "factory", "warehouse"), of("deal_type", "sale")], [of("category", "land")], [of("category", "factory"), of("deal_type", "lease")],
                          [of("deal_type", "sale")], [of("category", "warehouse")]])
    if among.random() < 0.5:
        asked = [*asked, {"op": "<=", "args": [{"property": "sale_price_krw"}, among.randrange(10, 90) * 100_000_000]}]
    if among.random() < 0.3:
        asked = [*asked, {"op": ">=", "args": [{"property": "area_m2"}, among.randrange(1, 50) * 100]}]
    return urllib.parse.quote(json.dumps(asked[0] if len(asked) == 1 else {"op": "and", "args": asked}))


pick = lambda of, among=rng: of[among.randrange(len(of))]
READS = [
    ("매물 하나", None, lambda: f"/v1/listings/{pick(numbered)}"),
    ("목록 (모두)", None, lambda: "/v1/listings"),
    ("목록 (지도 화면 안)", None, lambda: f"/v1/listings?bbox={box()}"),
    ("목록 (필터)", None, lambda: f"/v1/listings?filter={filtered()}"),
    ("목록 (싼 순)", None, lambda: f"/v1/listings?sort=price_asc&bbox={box(0.5)}"),
    ("수 (지도 화면 안)", None, lambda: f"/v1/listings/count?bbox={box()}"),
    ("수 (필터)", None, lambda: f"/v1/listings/count?filter={filtered()}"),
    ("산업단지별 수", None, lambda: "/v1/listings/complex-counts"),
    ("지도 조각 z6", None, lambda: "/v1/listings/tiles/{}/{}/{}".format(*tile(6))),
    ("지도 조각 z9", None, lambda: "/v1/listings/tiles/{}/{}/{}".format(*tile(9))),
    ("지도 조각 z12", None, lambda: "/v1/listings/tiles/{}/{}/{}".format(*tile(12))),
    ("지도 조각 z9 (필터)", None, lambda: "/v1/listings/tiles/{}/{}/{}?filter={}".format(*tile(9), filtered())),
    ("회원의 목록 (지도 화면 안)", SELLER, lambda: f"/v1/listings?bbox={box()}"),
    ("내 매물", SELLER, lambda: "/v1/listings?view=mine"),
    ("내 매물 하나", SELLER, lambda: f"/v1/listings/{pick(own)}?view=mine"),
    ("사업장 매물 수", SELLER, lambda: f"/v1/organizations/{BUSINESS}/listing-counts"),
    ("올리기 제한", SELLER, lambda: f"/v1/organizations/{BUSINESS}/posting-restriction"),
]

# Where a photo must be the writer's own upload, these are.
PHOTOS_ARE_KEPT = sql("SELECT count(*) FROM information_schema.columns WHERE table_schema = 'listing' AND table_name = 'photo_upload' AND column_name = 'photo'") == "1"
made = {}  # listing -> its fields
tags = {}  # listing -> the version it is at


def fields(member):
    photos = [f"media/listing-photo/sha256/{rng.randrange(16**64):064x}.jpg" for _ in range(8)]
    if PHOTOS_ARE_KEPT:
        sql("INSERT INTO listing.photo_upload (upload_id, member_id, photo, asked_at) VALUES " + ",".join(f"(gen_random_uuid(), '{member}', '{each}', now() - interval '2 days')" for each in photos))
    return {"category": "land", "transaction_method": "direct", "deal_type": "sale", "visibility": "public", "scope": "all", "sale_price_krw": rng.randrange(1, 90) * 100_000_000,
            "parcels": [{"pnu": f"99999{rng.randrange(400):05d}1{rng.randrange(9000):04d}0000"}], "spaces": [], "photos": photos,
            "description": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "합성 설명 " * 80}]}]}}


def noted(listing, answer):
    if answer.tag:
        tags[listing] = answer.tag
    return answer


def create(copy, member, organization, key=None, body=None):
    body = body or fields(member)
    answer = ask(copy, f"/v1/listings?organization_id={organization}", member, "POST", body, {"Idempotency-Key": key} if key else None)
    if answer.status == 201:
        listing = answer.location.rsplit("/", 1)[1]
        made[listing] = body
        noted(listing, answer)
    return answer


def edit(copy, member, listing, tag=None, among=rng):
    made[listing] = made[listing] | {"sale_price_krw": among.randrange(1, 90_000) * 100_000}
    return noted(listing, ask(copy, f"/v1/listings/{listing}", member, "PUT", made[listing], {"If-Match": tag or tags[listing]}))


def step(copy, member, listing, which, body=None, tag=None):
    return noted(listing, ask(copy, f"/v1/listings/{listing}/{which}", member, "POST", body, {"If-Match": tag or tags[listing]}))


def newest(copy, member, listing):
    return noted(listing, ask(copy, f"/v1/listings/{listing}?view=mine", member))


def published(count, copy=COPIES[0]):
    out = []
    for _ in range(count):
        listing = well(create(copy, BROKER, OFFICE), "create").location.rsplit("/", 1)[1]
        well(step(copy, BROKER, listing, "publish"), "publish")
        out.append(listing)
    return out


# ---- one write at a time.
def rest(seconds):
    before, at = {name: cpu(name) for name in ALL}, time.monotonic()
    time.sleep(seconds)
    took = time.monotonic() - at
    return {name: (cpu(name) - before[name]) / took for name in ALL}  # ms of CPU a second


def each_costs(label, asks):
    """What one of `asks` costs, asked one after another at the first copy."""
    fresh()
    counts("SELECT pg_stat_statements_reset()")
    started, at, waits, answers = {name: cpu(name) for name in ALL}, time.monotonic(), [], collections.Counter()
    for one in asks:
        answer = one()
        answers[answer.status] += 1
        waits.append(answer.wait)
        if answer.status >= 400:
            print("   ", label, answer.status, answer.text[:200], flush=True)
        time.sleep(0.03)
    took, count = time.monotonic() - at, len(waits)
    used = {name: max(0, (cpu(name) - started[name] - idle[name] * took) / count) for name in ALL}
    asked = counts(f"""SELECT s.calls, round(s.total_exec_time::numeric, 1), left(regexp_replace(s.query, '\\s+', ' ', 'g'), 110) FROM pg_stat_statements s
                    JOIN pg_roles r ON r.oid = s.userid WHERE r.rolname = '{LOGIN}' ORDER BY s.total_exec_time DESC""").splitlines()
    statements = sum(int(line.split("|")[0]) for line in asked) / count
    print(f"| {label} | {' '.join(f'{status}×{n}' for status, n in answers.items())} | {used[COPIES[0]]:.1f} | {used[MEMBER]:.1f} | {used[DB]:.1f} | {statements:.1f} | {statistics.median(waits):.1f} / {sorted(waits)[int(count * 0.95)]:.1f} |", flush=True)
    dearest[label] = [f"{int(line.split('|')[0]) / count:.1f}× {float(line.split('|')[1]) / int(line.split('|')[0]):.2f} ms  {line.split('|', 2)[2]}" for line in asked[:4]]


dearest = {}


def writes():
    copy, count = COPIES[0], 40
    print("\n| 쓰기 | 답 | 매물 ms | 회원 ms | DB ms | DB 물음 | 기다림 가운데 / 95% ms |\n|---|---|---|---|---|---|---|", flush=True)
    keep = lambda answer, into: (into.append(answer.location.rsplit("/", 1)[1]) if answer.status == 201 else None, answer)[1]
    bodies, offices, direct = [fields(BROKER) for _ in range(2 * count)], [], []
    each_costs("만들기 (사무소)", [lambda body=body: keep(create(copy, BROKER, OFFICE, body=body), offices) for body in bodies])
    out, drafts = offices[:count], offices[count:]
    each_costs("고치기 (초안)", [lambda one=one: edit(copy, BROKER, one) for one in out])
    each_costs("공개하기 (사진 8장)", [lambda one=one: step(copy, BROKER, one, "publish") for one in out])
    each_costs("고치기 (공개된 것)", [lambda one=one: edit(copy, BROKER, one) for one in out])
    each_costs("아직 내놓음", [lambda one=one: ask(copy, f"/v1/listings/{one}/still-offered", BROKER, "POST", {}) for one in out])
    each_costs("공동중개 동의", [lambda one=one: ask(copy, f"/v1/listings/{one}/co-brokerage", BROKER, "PUT", {"agreed": True}) for one in out])
    for one in out:
        newest(copy, BROKER, one)
    each_costs("내리기 (사진 8장)", [lambda one=one: step(copy, BROKER, one, "close", {"reason": "withdrawn"}) for one in out])
    each_costs("버리기 (초안)", [lambda one=one: step(copy, BROKER, one, "discard") for one in drafts])
    bodies = [fields(SELLER) for _ in range(count)]
    each_costs("만들기 (사업자, 국세청 확인)", [lambda body=body: keep(create(copy, SELLER, BUSINESS, body=body), direct) for body in bodies])
    each_costs("심사에 맡기기", [lambda one=one: step(copy, SELLER, one, "submit") for one in direct])
    each_costs("도로 가져오기", [lambda one=one: step(copy, SELLER, one, "withdraw") for one in direct])
    for one in direct:
        step(copy, SELLER, one, "discard")
    files, uploads = [os.urandom(20_000) for _ in range(count)], []

    def wanted(file):
        answer = ask(copy, "/v1/listings/photos", BROKER, "POST", {"sha256": hashlib.sha256(file).hexdigest(), "media_type": "image/jpeg", "size_bytes": len(file)}, {"Accept-Encoding": "identity"})
        if answer.status < 400:
            uploads.append((json.loads(answer.text), file))
        return answer

    each_costs("사진 올릴 주소", [lambda file=file: wanted(file) for file in files])
    trusted = ssl.create_default_context(cafile=f"{os.environ['RUN']}/ca.pem")
    for upload, file in uploads:
        with urllib.request.urlopen(urllib.request.Request(upload["url"], data=file, headers=upload["headers"], method="PUT"), context=trusted) as answer:
            answer.read()
    each_costs("사진 확인", [lambda upload=upload: ask(copy, f"/v1/listings/photos/{upload['upload_id']}", BROKER, "POST") for upload, _ in uploads])
    print("\nthe dearest statements of each write (how many a write, ms each):")
    for label, statements in dearest.items():
        print(f"{label}:")
        for line in statements:
            print("   ", line)


# ---- what a connection holds.
def connections():
    found = []
    for pid in (GROUPS[DB] / "cgroup.procs").read_text().split():
        try:
            if f" {LOGIN} " in pathlib.Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode():
                found.append(pid)
        except OSError:
            pass
    return found


def holds(pid):
    """What the connection's process holds of its own, in MB: not the buffers all of them share, which count as its own while only it has touched them."""
    try:
        return int(re.search(r"Pss_Anon:\s+(\d+)", pathlib.Path(f"/proc/{pid}/smaps_rollup").read_text())[1]) / 1000
    except (OSError, TypeError):
        return 0


def anonymous(pid):
    try:
        return int(re.search(r"RssAnon:\s+(\d+)", pathlib.Path(f"/proc/{pid}/status").read_text())[1]) / 1000
    except (OSError, TypeError):
        return 0


def anew():
    old = set(connections())
    sql(f"SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity WHERE usename = '{LOGIN}'")
    while old & set(connections()):
        time.sleep(0.02)


def held(label, one, count=40):
    """The less of two tries: a round of the service's own may come between and use the same connection."""
    tries = [once_held(one, count) for _ in range(2)]
    answers = sum((each[0] for each in tries), collections.Counter())
    first, after, most = (min(each[n] for each in tries) for n in (1, 2, 3))
    print(f"| {label} | {' '.join(f'{status}×{n}' for status, n in answers.items())} | {first:.1f} | {after:.1f} | {most:.1f} |", flush=True)


def once_held(one, count):
    fresh()
    anew()
    first = one()
    time.sleep(0.05)
    after_one = max(map(holds, connections()), default=0)
    most, done = [0.0], threading.Event()

    def watch():
        seen, turn = connections(), 0
        while not done.is_set():
            turn += 1
            if turn % 100 == 0:
                seen = connections()
            most[0] = max([most[0], *map(anonymous, seen)])
            time.sleep(0.001)

    watcher = threading.Thread(target=watch)
    watcher.start()
    answers = collections.Counter([first.status])
    for _ in range(count):
        answers[one().status] += 1
    done.set()
    watcher.join()
    after = connections()
    shared = max((anonymous(pid) - holds(pid) for pid in after), default=0)
    return answers, after_one, max(map(holds, after), default=0), most[0] - max(0, shared)


def contexts(pid):
    """What the database says the connection's memory is for, the largest first."""
    at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 1))
    inside = sql(f"SELECT pid FROM pg_stat_activity WHERE usename = '{LOGIN}'").splitlines()
    of = next(each for each in inside if f"NSpid:\t{pid}\t{each}\n" in pathlib.Path(f"/proc/{pid}/status").read_text())
    sql(f"SELECT pg_log_backend_memory_contexts({of})")
    time.sleep(1)
    told = subprocess.run(["docker", "logs", "--since", at, named(DB)], capture_output=True, text=True)
    sums = collections.Counter()
    many = collections.Counter()
    for line in (told.stdout + told.stderr).splitlines():
        found = re.search(r"level: \d+; (?:(\d+) more child contexts containing|([A-Za-z_ ]+?)(?:: .*)?:) (\d+) total in", line)
        if found:
            name = found[2] or "(more)"
            sums[name] += int(found[3])
            many[name] += int(found[1] or 1)
    print("    " + ", ".join(f"{name} {total / 1e6:.2f} MB ({many[name]})" for name, total in sums.most_common(9)), flush=True)


def memory():
    # The other copy's rounds would use connections of their own beside ours.
    run("docker", "pause", named(COPIES[1]))
    try:
        memory_of_one()
    finally:
        run("docker", "unpause", named(COPIES[1]))


def memory_of_one():
    anew()
    waiting = subprocess.Popen(["docker", "exec", named(DB), "psql", "--no-psqlrc", "-U", LOGIN, "-d", "foundation", "-c", "SELECT 1", "-c", "SELECT pg_sleep(3)"], stdout=subprocess.DEVNULL)
    time.sleep(1.5)
    print(f"\na connection just opened holds {max(map(holds, connections()), default=0):.1f} MB", flush=True)
    waiting.wait()
    anew()
    time.sleep(65)
    print(f"after a minute of the service's own rounds alone: {', '.join(f'{holds(pid):.1f}' for pid in connections())} MB", flush=True)
    print("\n| 물음 | 답 | 한 번 뒤 MB | 마흔 번 더 뒤 MB | 도는 동안 가장 클 때 MB |\n|---|---|---|---|---|", flush=True)
    for label, who, make in READS:
        held(label, lambda who=who, make=make: ask(COPIES[0], make(), who))
    listing = published(1)[0]
    held("고치기 (공개된 것)", lambda: edit(COPIES[0], BROKER, listing))
    held("만들기 (사무소)", lambda: create(COPIES[0], BROKER, OFFICE), 20)
    held("공개하고 내리기 (사진 8장)", lambda: (step(COPIES[0], BROKER, published(1)[0], "close", {"reason": "withdrawn"})), 10)

    print("\nevery question mixed, on the same connections: how much each holds as it goes on")
    anew()
    at = 0
    fresh()
    for until in (1, 20, 50, 100, 200, 400, 800, 1600, 2400):
        while at < until:
            at += 1
            if at % 12 == 0:
                edit(COPIES[0], BROKER, listing)
            else:
                _, who, make = pick(READS)
                ask(COPIES[0], make(), who)
        sizes = sorted(map(holds, connections()), reverse=True)
        print(f"  after {until} questions: {', '.join(f'{size:.1f}' for size in sizes)} MB", flush=True)
    contexts(max(connections(), key=holds))


# ---- a crowd.
def rests(among, about, until):
    """Someone's pause of about this many seconds."""
    time.sleep(max(0, min(among.expovariate(1 / about) if about else 0, until - time.monotonic())))


def looks(copy, among, tell, until, about):
    """One who moves over the map: each move asks the list, how many there are and four tiles, and one in three opens a listing."""
    wanted = f"filter={filtered(among)}&" if among.random() < 0.4 else ""
    while time.monotonic() < until:
        rests(among, about, until)
        size = among.choice([0.05, 0.15, 0.5])
        at = box(size, among)
        tell("목록", ask(copy, f"/v1/listings?{wanted}bbox={at}"))
        tell("수", ask(copy, f"/v1/listings/count?{wanted}bbox={at}"))
        z, x, y = tile(among.choice([8, 10, 11, 12, 13]), among)
        for n in range(4):
            tell("지도 조각", ask(copy, f"/v1/listings/tiles/{z}/{x + n % 2}/{y + n // 2}" + (f"?{wanted[:-1]}" if wanted else "")))
        if among.random() < 0.33:
            tell("매물 하나", ask(copy, f"/v1/listings/{pick(numbered, among)}"))


def changes(copy, among, tell, until, about, mine):
    """One who opens their listing to change it and saves, over and over; every fourth time a new one goes out and comes down."""
    turn = 0
    while time.monotonic() < until:
        turn += 1
        rests(among, about, until)
        listing = mine[turn % len(mine)]
        tell("고치려고 열기", newest(copy, BROKER, listing))
        tell("고치기", edit(copy, BROKER, listing, among=among))
        if turn % 4 == 0:
            answer = create(copy, BROKER, OFFICE)
            tell("만들기", answer)
            if answer.status == 201:
                new = answer.location.rsplit("/", 1)[1]
                tell("공개하기", step(copy, BROKER, new, "publish"))
                tell("내리기", step(copy, BROKER, new, "close", {"reason": "withdrawn"}))


def opens(copy, among, tell, until, about):
    """One who opens the site's first screen as everyone does, over and over: the same list, count, complexes and four tiles of the country.
    Half hold what they were given and ask whether it stands, as a browser does."""
    held, holds_them = {}, among.random() < 0.5
    first = ["/v1/listings?page_size=20", "/v1/listings/count", "/v1/listings/complex-counts"] + [f"/v1/listings/tiles/7/{x}/{y}" for x in (108, 109) for y in (49, 50)]
    while time.monotonic() < until:
        rests(among, about, until)
        for path in first:
            answer = ask(copy, path, more={"If-None-Match": held[path]} if holds_them and path in held else None)
            held[path] = answer.tag
            tell("첫 화면의 " + ("목록" if "page_size" in path else "지도 조각" if "tiles" in path else "수" if path.endswith("/count") else "단지마다의 수"), answer)


def crowd(copies, lookers, changers, theirs, about=0, seconds=15, looks=looks):
    fresh()
    told, waits, lock = collections.defaultdict(collections.Counter), collections.defaultdict(list), threading.Lock()
    until, from_then = time.monotonic() + 3 + seconds, time.monotonic() + 3

    def tell(kind, answer):
        # The first three seconds fill the caches and open the connections.
        if time.monotonic() >= from_then:
            with lock:
                told[kind][answer.status] += 1
                waits[kind].append(answer.wait)

    people = [threading.Thread(target=looks, args=(copies[n % len(copies)], random.Random(n), tell, until, about)) for n in range(lookers)]
    people += [threading.Thread(target=changes, args=(copies[n % len(copies)], random.Random(1000 + n), tell, until, about, theirs[2 * n:2 * n + 2])) for n in range(changers)]
    health, most = [], {"db": 0.0, "one": 0.0, "all": 0.0, "count": 0, "service": 0.0}

    def well_asked():
        while time.monotonic() < until:
            for copy in copies:
                health.append(ask(copy, "/healthz"))
            time.sleep(0.5)

    def watch():
        while time.monotonic() < until:
            sizes = list(map(holds, connections()))
            most.update(db=max(most["db"], anon_of(DB)), one=max([most["one"], *sizes]), all=max(most["all"], sum(sizes)), count=max(most["count"], len(sizes)),
                        service=max([most["service"], *map(anon_of, copies)]))
            time.sleep(0.2)

    beside = [threading.Thread(target=well_asked), threading.Thread(target=watch)]
    for one in people + beside:
        one.start()
    time.sleep(3)
    counts("SELECT pg_stat_statements_reset()")
    started = {name: (cpu(name), throttled(name)) for name in ALL}
    time.sleep(seconds)
    used = {name: ((cpu(name) - started[name][0]) / seconds / 10, (throttled(name) - started[name][1]) / seconds) for name in ALL}  # % of a core, ms a second
    for one in people + beside:
        one.join()
    total = sum(sum(counted.values()) for counted in told.values())
    print(f"\n== {len(copies)} cop{'y' if len(copies) == 1 else 'ies'}, {lookers} who {looks.__name__} and {changers} who change, {f'about {about} s between what each does' if about else 'none of them resting'}: {total / seconds:.0f} answers a second", flush=True)
    print("   service " + ", ".join(f"{used[copy][0] / SIZES[copy][0]:.0f}% of its size ({used[copy][1]:.0f} ms a second held back)" for copy in copies)
          + f"; member service {used[MEMBER][0]:.0f}% of a core; database {used[DB][0] / SIZES[DB][0]:.0f}% of its size; the service holds {most['service']:.0f} MB")
    print(f"   the database's processes hold {most['db']:.0f} MB; the {most['count']} connections of the service {most['all']:.1f} MB together, one at most {most['one']:.1f} MB")
    print("   the database's own count of its work, ms a second: " + counts("""SELECT string_agg(name || ' ' || round((took / %d)::numeric), ', ' ORDER BY took DESC)
        FROM (SELECT r.rolname AS name, sum(s.total_exec_time + s.total_plan_time) AS took FROM pg_stat_statements s JOIN pg_roles r ON r.oid = s.userid GROUP BY 1) t""" % seconds))
    for line in counts(f"""SELECT s.calls || '× ' || round((s.total_exec_time / s.calls)::numeric, 2) || ' ms (planned ' || s.plans || '×, ' || round(s.total_plan_time::numeric / greatest(s.plans, 1), 2) || ' ms)  ' ||
        left(regexp_replace(s.query, '\\s+', ' ', 'g'), 130) FROM pg_stat_statements s JOIN pg_roles r ON r.oid = s.userid WHERE r.rolname = '{LOGIN}' ORDER BY s.total_exec_time DESC LIMIT 6""").splitlines():
        print("     ", line)
    print(f"   health: {sum(each.status != 200 for each in health)} of {len(health)} not well, the slowest {max(each.wait for each in health):.0f} ms")
    for kind, all_waits in waits.items():
        all_waits.sort()
        print(f"   {kind}: {' '.join(f'{status}×{n}' for status, n in sorted(told[kind].items()))}, {len(all_waits) / seconds:.1f} a second, "
              f"{statistics.median(all_waits):.0f} / {all_waits[int(len(all_waits) * 0.95)]:.0f} / {all_waits[-1]:.0f} ms (half, 95%, slowest)")


def at_production_size(on=True):
    for name, (cores, bytes_) in SIZES.items():
        run("docker", "update", "--cpus", f"{cores if on else 4}", "--memory", bytes_, "--memory-swap", bytes_, named(name))


def store_is_away(ms):
    """Whether the photo store now answers this much later, as one across the network does."""
    pid = run("docker", "inspect", "--format", "{{.State.Pid}}", named("aws-1"))
    subprocess.run(["modprobe", "sch_netem"], capture_output=True)
    done = subprocess.run(["nsenter", "-t", pid, "-n", "tc", "qdisc", "replace", "dev", "eth0", "root", "netem", "delay", f"{ms}ms"], capture_output=True, text=True)
    print(f"\nthe photo store {ms} ms away: {'yes' if not done.returncode else 'no, ' + done.stderr.strip()[:200]}", flush=True)
    return not done.returncode


def crowds():
    for copy in COPIES:
        well(ask(copy, "/healthz"), copy)
    at_production_size()
    theirs = published(64)
    before = deadlocks()
    for copies, lookers, changers, about in ((1, 4, 0, 0), (1, 14, 2, 0), (2, 14, 2, 0), (2, 56, 8, 0), (2, 200, 24, 0), (1, 50, 5, 5), (1, 100, 10, 5), (2, 100, 10, 5), (2, 200, 20, 5)):
        crowd(COPIES[:copies], lookers, changers, theirs, about)
    print(f"\ndeadlocks: {deadlocks() - before}")


def repeats():
    """Many who ask the same, while no one changes a listing and while some do."""
    at_production_size()
    theirs = published(40)
    for copies, lookers, changers, about in ((1, 20, 0, 0), (1, 20, 2, 0), (2, 100, 0, 5), (2, 100, 10, 5), (2, 200, 20, 5)):
        crowd(COPIES[:copies], lookers, changers, theirs, about, looks=opens)


def reads():
    print("\n| 읽기 | 답 | 매물 ms | 회원 ms | DB ms | DB 물음 | 기다림 가운데 / 95% ms |\n|---|---|---|---|---|---|---|", flush=True)
    for label, who, make in READS:
        each_costs(label, [lambda who=who, make=make: ask(COPIES[0], make(), who) for _ in range(40)])


# ---- two copies change one listing at once.
def together(asks):
    """Every one of `asks` let go at the same moment; their answers in order."""
    gate, answers = threading.Barrier(len(asks)), [None] * len(asks)

    def one(n, call):
        ask(COPIES[n % 2], "/healthz")  # the connection is open before the gate
        gate.wait()
        answers[n] = call(COPIES[n % 2])

    threads = [threading.Thread(target=one, args=(n, call)) for n, call in enumerate(asks)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    return answers


def version_of(listing):
    return sql(f"SELECT l.version || ' ' || (SELECT count(*) FROM listing.listing_version v WHERE v.listing_id = l.listing_id) || ' ' || l.publication FROM listing.listing l WHERE l.listing_id = '{listing}'")


def told(answers):
    return " ".join(f"{status}×{n}" for status, n in sorted(collections.Counter(each.status for each in answers).items()))


def overlaps():
    before, rounds, listing = deadlocks(), 25, published(1)[0]
    counted, slowest, wins = collections.Counter(), 0, collections.Counter()
    began = int(version_of(listing).split()[0])
    for _ in range(rounds):
        tag = newest(COPIES[0], BROKER, listing).tag
        answers = together([lambda copy: ask(copy, f"/v1/listings/{listing}", BROKER, "PUT", made[listing] | {"sale_price_krw": rng.randrange(1, 90_000) * 100_000}, {"If-Match": tag})] * 8)
        counted.update(each.status for each in answers)
        wins[sum(each.status == 200 for each in answers)] += 1
        slowest = max(slowest, *(each.wait for each in answers))
    print(f"\neight changes of one version at once, four at each copy, {rounds} rounds: {dict(counted)}; in each round this many won: {dict(wins)}; the slowest answer {slowest:.0f} ms; "
          f"the listing went from version {began} to (version, versions kept, publication) {version_of(listing)}", flush=True)

    tries = []

    def until_in(copy):
        for turn in range(1, 60):
            answer = ask(copy, f"/v1/listings/{listing}?view=mine", BROKER)
            answer = ask(copy, f"/v1/listings/{listing}", BROKER, "PUT", made[listing] | {"sale_price_krw": rng.randrange(1, 90_000) * 100_000}, {"If-Match": answer.tag})
            if answer.status != 412:
                tries.append(turn)
                return answer
        return answer

    began = version_of(listing)
    answers = together([until_in] * 8)
    print(f"eight who read again and save again until theirs is in: {told(answers)}, tries {sorted(tries)}; from {began} to {version_of(listing)}", flush=True)

    for what, first, second in (
        ("a change and a close", lambda tag, one: lambda copy: ask(copy, f"/v1/listings/{one}", BROKER, "PUT", made[one], {"If-Match": tag}),
         lambda tag, one: lambda copy: ask(copy, f"/v1/listings/{one}/close", BROKER, "POST", {"reason": "sold"}, {"If-Match": tag})),
        ("two closes", lambda tag, one: lambda copy: ask(copy, f"/v1/listings/{one}/close", BROKER, "POST", {"reason": "sold"}, {"If-Match": tag}),
         lambda tag, one: lambda copy: ask(copy, f"/v1/listings/{one}/close", BROKER, "POST", {"reason": "withdrawn"}, {"If-Match": tag})),
        ("a change and a yes to sharing it", lambda tag, one: lambda copy: ask(copy, f"/v1/listings/{one}", BROKER, "PUT", made[one], {"If-Match": tag}),
         lambda _, one: lambda copy: ask(copy, f"/v1/listings/{one}/co-brokerage", BROKER, "PUT", {"agreed": True})),
    ):
        seen, ends = collections.Counter(), collections.Counter()
        for one in published(12):
            answers = together([first(tags[one], one), second(tags[one], one)])
            seen[" and ".join(str(each.status) for each in answers)] += 1
            ends[version_of(one)] += 1
        print(f"{what} of one version at once, one at each copy, 12 listings: {dict(seen)}; (version, versions kept, publication) {dict(ends)}", flush=True)

    seen, listings = collections.Counter(), collections.Counter()
    for n in range(12):
        key, body = f"crowd-{n}", fields(BROKER)
        answers = together([lambda copy: ask(copy, f"/v1/listings?organization_id={OFFICE}", BROKER, "POST", body, {"Idempotency-Key": key})] * 6)
        seen.update(each.status for each in answers)
        listings[len({each.location for each in answers})] += 1
    kept_ = sql("SELECT count(*), count(DISTINCT idempotency_key) FROM listing.listing WHERE idempotency_key LIKE 'crowd-%'")
    print(f"one listing sent six times at once with one key, three at each copy, 12 times: {dict(seen)}; this many listings answered each time: {dict(listings)}; kept (listings, keys) {kept_}", flush=True)

    a_day = json.loads((pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/config/listing.contract.json").read_text())["x-listing"]["photo_upload"]["per_member_per_day"]
    sql(f"INSERT INTO listing.photo_upload (upload_id, member_id) SELECT gen_random_uuid(), '{BROKER}' FROM generate_series(1, {a_day} - 3 - (SELECT count(*) FROM listing.photo_upload WHERE member_id = '{BROKER}' AND asked_at > now() - interval '1 day'))")
    answers = together([lambda copy: ask(copy, "/v1/listings/photos", BROKER, "POST", {"sha256": f"{rng.randrange(16**64):064x}", "media_type": "image/jpeg", "size_bytes": 1000})] * 8)
    print(f"eight photos asked for at once with three left of the day: {told(answers)}", flush=True)
    print(f"deadlocks: {deadlocks() - before}")




# ---- how many statements a connection keeps.
def varied(among=rng):
    """One to five things a finder narrows by: every set of them is a statement of its own."""
    of = lambda name, *values: {"op": "in", "args": [{"property": name}, list(values)]}
    to = lambda name, by, most: {"op": by, "args": [{"property": name}, among.randrange(1, most)]}
    ways = [of("category", among.choice(["factory", "warehouse", "land"])), of("deal_type", among.choice(["sale", "lease"])), to("sale_price_krw", "<=", 9_000_000_000),
            to("sale_price_krw", ">=", 1_000_000_000), to("deposit_krw", "<=", 300_000_000), to("monthly_rent_krw", "<=", 30_000_000), to("area_m2", ">=", 5_000), to("area_m2", "<=", 20_000),
            to("floor_area_m2", ">=", 3_000), to("floor_area_m2", "<=", 12_000), of("zone_code", "UQ111", "UQ121"), of("jimok", "08"), of("form", "whole"),
            {"op": "=", "args": [{"property": "has_building"}, True]}]
    asked = among.sample(ways, among.randint(1, 5))
    return urllib.parse.quote(json.dumps(asked[0] if len(asked) == 1 else {"op": "and", "args": asked}))


def again(copy, statements=None, binary=None):
    """`copy` anew, each of its connections keeping at most this many statements, or running this `binary`."""
    was = json.loads(run("docker", "inspect", named(copy)))[0]
    assert not any("\n" in each for each in was["Config"]["Env"])
    env = pathlib.Path(os.environ["RUNNER_TEMP"], f"{copy}.env")
    env.write_text("".join((re.sub(r"(&statement-cache-capacity=\d+)?$", f"&statement-cache-capacity={statements}" if statements else "", each)
                            if each.startswith("FOUNDATION_PLATFORM_LISTING_API_DATABASE_URL=") else each) + "\n" for each in was["Config"]["Env"]))
    mounts = [part for one in was["Mounts"] if one["Destination"] != was["Config"]["Cmd"][0] for part in ("--volume", f"{one.get('Name') or one['Source']}:{one['Destination']}" + ("" if one["RW"] else ":ro"))]
    if binary:
        mounts += ["--volume", f"{binary}:{was['Config']['Cmd'][0]}:ro"]
    run("docker", "rm", "--force", named(copy))
    run("docker", "run", "--detach", "--name", named(copy), "--network", next(iter(was["NetworkSettings"]["Networks"])), "--env-file", str(env), *mounts, was["Config"]["Image"], *was["Config"]["Cmd"])
    GROUPS[copy], ADDRESS[copy] = group_of(copy), address_of(copy)
    kept.__dict__.pop("lines", None)
    for _ in range(300):
        if ask(copy, "/healthz").status == 200:
            return
        time.sleep(0.2)
    raise RuntimeError(f"{copy} does not answer: " + run("docker", "logs", "--tail", "5", named(copy)))


def asked_by_many(among, listing, count):
    """What people of every filter ask, one after another."""
    answers = collections.Counter()
    for n in range(count):
        turn = among.random()
        if n % 12 == 11:
            answer = edit(COPIES[0], BROKER, listing, among=among)
        elif turn < 0.6:
            wanted = f"filter={varied(among)}"
            at = f"&bbox={box(among.choice([0.05, 0.15, 0.5]), among)}" if among.random() < 0.7 else ""
            answer = ask(COPIES[0], among.choice([f"/v1/listings?{wanted}{at}", f"/v1/listings/count?{wanted}{at}",
                                                  "/v1/listings/tiles/{}/{}/{}?".format(*tile(among.choice([9, 11, 12, 13]), among)) + wanted]))
        else:
            _, who, make = pick(READS, among)
            answer = ask(COPIES[0], make(), who)
        answers[answer.status] += 1
    return answers


def caches():
    run("docker", "pause", named(COPIES[1]))
    listing = None
    print("\n| 문장 기억 | 답 | 연결이 쥐는 MB | 매물 ms (물음마다) | DB ms (물음마다) | 준비한 문장의 종류 |\n|---|---|---|---|---|---|", flush=True)
    for label, statements, plans in (("100 (지금)", 100, "auto"), ("100, 늘 새 계획", 100, "force_custom_plan"), ("40", 40, "auto"), ("20", 20, "auto"), ("10", 10, "auto"), ("5", 5, "auto"), ("100 (다시)", 100, "auto")):
        sql(f"ALTER ROLE {LOGIN} SET plan_cache_mode = {plans}")
        again(COPIES[0], statements)
        listing = listing or published(1)[0]
        newest(COPIES[0], BROKER, listing)
        fresh()
        among = random.Random(77)
        asked_by_many(among, listing, 900)
        fresh()
        counts("SELECT pg_stat_statements_reset()")
        before, at = {name: cpu(name) for name in ALL}, time.monotonic()
        answers = asked_by_many(among, listing, 700)
        took = time.monotonic() - at
        used = {name: (cpu(name) - before[name] - idle[name] * took) / 700 for name in ALL}
        kinds = counts(f"SELECT count(*) FROM pg_stat_statements s JOIN pg_roles r ON r.oid = s.userid WHERE r.rolname = '{LOGIN}'")
        sizes = sorted(map(holds, connections()), reverse=True)
        print(f"| {label} | {' '.join(f'{status}×{n}' for status, n in sorted(answers.items()))} | {', '.join(f'{size:.1f}' for size in sizes)} | {used[COPIES[0]]:.2f} | {used[DB]:.2f} | {kinds} |", flush=True)
        if statements in (100, 20):
            contexts(max(connections(), key=holds))
    sql(f"ALTER ROLE {LOGIN} RESET plan_cache_mode")
    run("docker", "unpause", named(COPIES[1]))
    # The same crowd with each: what it does to the database and to the waits.
    global filtered
    filtered = varied
    theirs = published(20)
    for statements in (100, 20, 10):
        for copy in COPIES:
            again(copy, statements)
        at_production_size()
        print(f"\n#### each connection keeps at most {statements} statements", flush=True)
        crowd(COPIES, 100, 10, theirs, 5, 25)
        at_production_size(False)


def at_rest():
    global idle
    time.sleep(75)
    counts("SELECT pg_stat_statements_reset()")
    idle = rest(60)
    print(", ".join(f"{name} {used * 60:.0f} ms of CPU a minute" for name, used in idle.items()))
    print(counts(f"""SELECT s.calls, round((s.total_exec_time / s.calls)::numeric, 1), left(regexp_replace(s.query, '\\s+', ' ', 'g'), 150) FROM pg_stat_statements s
              JOIN pg_roles r ON r.oid = s.userid WHERE r.rolname = '{LOGIN}' ORDER BY s.total_exec_time DESC LIMIT 5"""), flush=True)


EDITIONS = [("listing.listing", ("by_a_new_listing", "by_a_listing", "by_a_listing_gone")), ("member.organization", ("by_an_organization",)), ("member.member", ("by_a_member",))]


def turned(how):
    for table, triggers in EDITIONS:
        for trigger in triggers:
            sql(f"ALTER TABLE {table} {how} TRIGGER what_is_out_changes_{trigger}")


def before():
    """From here on both copies are the build before the answers were kept, and no write says that what is out changed."""
    at_production_size(False)
    turned("DISABLE")
    for copy in COPIES:
        again(copy, binary=os.environ["BEFORE"])
        print(copy, "is the build before, healthy:", ask(copy, "/healthz").status)
    at_rest()


def after():
    """From here on both copies are this branch's image as it is."""
    at_production_size(False)
    turned("ENABLE")
    for copy in COPIES:
        again(copy, binary=None)
        print(copy, "is this branch's, healthy:", ask(copy, "/healthz").status)
    at_rest()


def mixed():
    """What a connection holds after a crowd's many kinds of questions, and what one costs then."""
    global filtered
    as_before, filtered = filtered, varied
    run("docker", "pause", named(COPIES[1]))
    try:
        mixed_at_one()
    finally:
        run("docker", "unpause", named(COPIES[1]))
        filtered = as_before


def mixed_at_one():
    listing = published(1)[0]
    newest(COPIES[0], BROKER, listing)
    among = random.Random(77)
    fresh()
    asked_by_many(among, listing, 900)
    fresh()
    before, at = {name: cpu(name) for name in ALL}, time.monotonic()
    answers = asked_by_many(among, listing, 700)
    took = time.monotonic() - at
    used = {name: (cpu(name) - before[name] - idle[name] * took) / 700 for name in ALL}
    sizes = sorted(map(holds, connections()), reverse=True)
    print(f"{dict(answers)}: connections {', '.join(f'{size:.1f}' for size in sizes)} MB; listing {used[COPIES[0]]:.2f} ms, database {used[DB]:.2f} ms a question", flush=True)


def said():
    for copy in COPIES:
        lines = subprocess.run(["docker", "logs", named(copy)], capture_output=True, text=True)
        bad = [line for line in (lines.stdout + lines.stderr).splitlines() if '"level":"ERROR"' in line or '"level":"WARN"' in line]
        texts = collections.Counter(re.sub(r"[0-9a-f-]{36}", "…", str(json.loads(line).get("fields", line)))[:260] for line in bad if line.startswith("{"))
        print(f"\n{copy} said {len(bad)} warnings and errors:")
        for text, count in texts.most_common(8):
            print("   ", count, text)


failed = 0
for part in [globals()[name] for name in sys.argv[1:]] or [writes, memory, crowds, overlaps, said]:
    print(f"\n######## {part.__name__}", flush=True)
    began = time.monotonic()
    try:
        part()
    except Exception:
        failed += 1
        traceback.print_exc(file=sys.stdout)
    print(f"({part.__name__}: {time.monotonic() - began:.0f} s)", flush=True)
sys.exit(1 if failed else 0)

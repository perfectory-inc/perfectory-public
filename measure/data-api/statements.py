"""What each statement of the data API's reads costs, and what the same answer costs when it is asked the other way: one
connection kept open with the statement prepared once, the small tables in memory, the figures in the program. The CPU of
this process alone, one thread, on the nation's files. usage: statements.py <nation directory> [rounds, 60]"""

import json
import math
import pathlib
import random
import sqlite3
import statistics
import sys
import time

import duckdb

N, ROUNDS = pathlib.Path(sys.argv[1]), int(sys.argv[2]) if len(sys.argv) > 2 else 60
CLOCK = time.process_time if sys.platform == "linux" else time.perf_counter
rng = random.Random(3)
engine = duckdb.connect(config={"autoload_known_extensions": "false", "autoinstall_known_extensions": "false", "memory_limit": "2469606195B", "threads": "1"})
files = {"copy_0": N / "parcels.duckdb", "near": N / "nearby.duckdb", "points": N / "factory-points.duckdb"}
# As many files stand open in the service: each look into the catalogue walks them all.
parts = json.loads((N / "deals-by-year/parts.json").read_text())["parts"]
for at, record in enumerate(parts.values(), 1):
    files[f"deals_{at}"] = N / "deals-by-year" / f"{record['sha256']}.part"
for name, path in files.items():
    engine.execute(f"ATTACH '{path.as_posix()}' AS {name} (READ_ONLY)")


def read(name):
    return json.loads((N / f"ask-{name}.json").read_text(encoding="utf-8"))


parcels, leaves, ended = read("parcels"), read("leaves"), read("ended")
towns = [leaf["code"] for leaf in leaves]


def opened(use):
    connection = engine.cursor()
    connection.execute(f"USE {use}")
    return connection


kept = {}


def prepared(use, sql, values):
    """The rows from a connection kept open, `sql` prepared on it once."""
    if (use, sql) not in kept:
        connection = opened(use)
        connection.execute(f"PREPARE held AS {sql}")
        kept[use, sql] = connection
    words = ", ".join("NULL" if value is None else repr(value) for value in values)
    return kept[use, sql].execute("EXECUTE held" + (f"({words})" if values else "")).fetchall()


def cost(ask, held):
    """Milliseconds of CPU for one, the median of batches of ten after the first ten."""
    took = []
    for at in range(0, len(held), 10):
        began = CLOCK()
        for one in held[at : at + 10]:
            ask(one)
        took.append((CLOCK() - began) / len(held[at : at + 10]) * 1000)
    return statistics.median(took[1:])


def some(rows):
    return [rng.choice(rows) for _ in range(ROUNDS + 10)]


rows = []


def both(title, use, sql, held):
    now = cost(lambda values: opened(use).execute(sql, values).fetchall(), held)
    then = cost(lambda values: prepared(use, sql, values), held)
    rows.append((title, now, then))
    print(f"| {title} | {now:.2f} | {then:.2f} |", flush=True)


def lot(pnu):
    return f"{pnu[:11]}{pnu[11:15]}", f"{pnu[:11]}{pnu[11:15]}:"


COLUMN = "SELECT count(*) = 1 FROM duckdb_columns() WHERE database_name = current_database() AND table_name = ? AND column_name = ?"
TABLE = "SELECT count(*) = 1 FROM information_schema.tables WHERE table_catalog = current_database() AND table_name = ?"
INSIDE = "SELECT complex_id FROM complex_edges WHERE y1 <= $2 AND y2 > $2 AND x1 + ($2 - y1) / (y2 - y1) * (x2 - x1) > $1 GROUP BY complex_id HAVING count(*) % 2 = 1 LIMIT 2"
SINGLE = "substr(r.code, 6) = '00000' AND substr(r.code, 3, 3) <> '000' AND r.full_name = r.name AND NOT EXISTS (SELECT 1 FROM regions s WHERE s.code = substr(r.code, 1, 2) || '00000000')"
REGIONS = f"SELECT r.code, r.name, r.full_name, r.lat, r.lon FROM regions r WHERE starts_with(r.code, ?) AND ((substr(r.code, 3) = '00000000') OR ({SINGLE})) ORDER BY r.code"
FORCE = """WITH asked AS (SELECT unnest(string_split($1, ',')) AS code), today AS (SELECT a.code AS asked, CASE WHEN m.code IS NULL THEN a.code WHEN m.status = 'current'
  THEN coalesce(m.current_code, a.code) END AS code FROM asked a LEFT JOIN region_moves m ON m.code = a.code), former AS (SELECT current_code, min(code) AS code FROM region_moves
  WHERE status = 'current' GROUP BY current_code HAVING count(*) = 1) SELECT r.code, r.name, r.full_name, r.lat, r.lon, former.code, today.asked FROM today JOIN regions r ON r.code = today.code
  LEFT JOIN former ON former.current_code = r.code"""
SIGUNGU = """SELECT left(code, 5), full_name FROM regions WHERE right(code, 5) = '00000' AND substr(code, 3, 3) <> '000'
  ORDER BY (lat - ?::DOUBLE) ^ 2 + ((lon - ?::DOUBLE) * cos(radians(lat))) ^ 2 NULLS LAST, code"""
ROADS = """SELECT underground, sub_no, pnu, sigungu, road_name, place_id FROM road_addresses WHERE main_no = ? AND sub_no = coalesce(?, sub_no) AND (underground OR NOT ?)
  AND road_name IN (?, ?, ?, ?, ?, ?, ?, ?)"""
NEAREST = """SELECT kind, row_key, name, detail, lat, lon FROM (SELECT *, sqrt(pow(111000 * (lat - $1), 2) + pow(111320 * cos(radians((lat + $1) / 2)) * (lon - $2), 2)) AS d FROM nearby_facilities)
  QUALIFY d <= 1.02 * min(d) OVER (PARTITION BY kind) + 1"""
STORES = """SELECT CAST(coalesce(sum(stores) FILTER (squared <= 250000), 0) AS BIGINT), CAST(coalesce(sum(stores) FILTER (squared <= 9000000), 0) AS BIGINT)
  FROM (SELECT stores, pow((lat - $1) * 111000, 2) + pow((lon - $2) * 90000, 2) AS squared FROM nearby_stores WHERE lat BETWEEN $3 AND $4 AND lon BETWEEN $5 AND $6)"""


def main():
    print(f"duckdb {duckdb.__version__}, one thread, {len(files)} files open, {ROUNDS} of each\n")
    print("| 문장 | 지금: 새 접속에서 새로 풀이 (ms) | 열어 둔 접속에서 준비된 문장 (ms) |\n|---|---|---|")
    ids, points = [[p["place_id"]] for p in some(parcels)], [[p["lon"], p["lat"]] for p in some(parcels)]
    both("장소의 지금 줄 (순서와 LIMIT 1)", "copy_0", "SELECT unit, scope, status, current_code, redirect_to FROM place_current WHERE place_id = ? ORDER BY unit, scope LIMIT 1", ids)
    both("장소의 지금 줄 (그냥)", "copy_0", "SELECT unit, scope, status, current_code, redirect_to, now_at FROM place_current WHERE place_id = ?", ids)
    both("장소의 지난 판들", "copy_0", "SELECT version_seq, status, current_code, redirect_to, release_id, published_at, removed FROM place_versions WHERE place_id = ? AND unit = ? AND scope = ? ORDER BY version_seq",
         [[p["place_id"], "parcel", p["pnu"][:2]] for p in some(parcels)])
    both("그 칸이 있나 (목차)", "copy_0", COLUMN, [["parcel_codes", "lat"]] * (ROUNDS + 10))
    both("그 표가 있나 (목차)", "copy_0", TABLE, [["complex_edges"]] * (ROUNDS + 10))
    both("필지의 점", "copy_0", "SELECT lat, lon FROM parcel_codes WHERE pnu = ?", [[p["pnu"]] for p in some(parcels)])
    both("그 점이 든 산업단지", "copy_0", INSIDE, points)
    both("번호의 장소", "copy_0", "SELECT place_id FROM place_of_code WHERE pnu = ?", [[p["pnu"]] for p in some(parcels)])
    both("동의 다른 코드", "copy_0", "SELECT code, held FROM other_codes WHERE code IN (SELECT unnest(string_split(?, ','))) ORDER BY held", [[code] for code in some(towns)])
    both("동에 합쳐진 옛 코드", "copy_0", "SELECT current_code, code FROM region_moves WHERE current_code IN (?, ?, ?, ?, ?) AND code <> current_code", [some(towns)[:5] for _ in range(ROUNDS + 10)])
    of_five = " OR ".join(["(pnu >= ? AND pnu < ?)"] * 5)
    lots = [[bound for p in some(parcels)[:5] for bound in lot(p["pnu"])] for _ in range(ROUNDS + 10)]
    both("동 다섯의 그 지번 (지금 번호)", "copy_0", f"SELECT pnu, place_id FROM parcel_codes WHERE {of_five}", lots)
    both("동 다섯의 그 지번 (있던 번호 모두)", "copy_0", f"SELECT pnu, place_id FROM place_of_code WHERE {of_five}", lots)
    both("시·군·구를 가까운 차례로", "copy_0", SIGUNGU, [[36.1, 127.5]] * (ROUNDS + 10))
    both("길 여덟의 그 건물 번호", "copy_0", ROADS, [[rng.randint(1, 240), None, False, *(f"마{rng.randrange(233) * 3}로" for _ in range(8))] for _ in range(ROUNDS + 10)])
    both("시·도 목록", "copy_0", REGIONS, [[""]] * (ROUNDS + 10))
    both("지역 코드 하나", "copy_0", FORCE, [[code] for code in some(towns)])
    both("지역 코드 200개", "copy_0", FORCE, [[",".join(rng.sample(towns, 200))] for _ in range(ROUNDS + 10)])
    both("가장 가까운 시설", "near", NEAREST, [[p["lat"], p["lon"]] for p in some(parcels)])
    both("둘레의 상가", "near", STORES, [[p["lat"], p["lon"], p["lat"] - 0.027, p["lat"] + 0.027, p["lon"] - 0.034, p["lon"] + 0.034] for p in some(parcels)])
    both("시·군·구의 고속도로", "near", "SELECT route_name, facility_name FROM nearby_highway_access_points WHERE sigungu = left(?, 5) ORDER BY ALL", [[p["pnu"]] for p in some(parcels)])
    both("공장 점 전부", "points", "SELECT industry, lon, lat, pnu, size, factories, in_complex FROM factory_points ORDER BY industry NULLS FIRST, pnu, size, in_complex", [[]] * 40)
    print(f"| 접속만 새로 열기 | {cost(lambda _: opened('copy_0'), [0] * (ROUNDS + 10)):.2f} | |")

    # The same small answers from memory. A loop of the program's language would be quicker still.
    small = {name: engine.execute(f"SELECT * FROM {name}").fetchall() for name in ("copy_0.regions", "copy_0.region_moves", "copy_0.other_codes", "copy_0.complex_edges", "near.nearby_facilities", "copy_0.complex_regions")}
    print("\nrows a service would hold in memory: " + ", ".join(f"{name.split('.')[1]} {len(held):,}" for name, held in small.items()))
    by_code = {row[0]: row for row in small["copy_0.regions"]}
    print(f"지역 코드 200개를 기억에서: {cost(lambda codes: [by_code.get(code) for code in codes], [rng.sample(towns, 200) for _ in range(ROUNDS + 10)]):.3f} ms")
    names = [column[0] for column in engine.execute("DESCRIBE near.nearby_facilities").fetchall()]
    at_lat, at_lon, at_kind = (names.index(each) for each in ("lat", "lon", "kind"))

    def nearest(p):
        least = {}
        across = 111320 * math.cos(math.radians(p["lat"]))
        for row in small["near.nearby_facilities"]:
            d = (111000 * (row[at_lat] - p["lat"])) ** 2 + (across * (row[at_lon] - p["lon"])) ** 2
            if d < least.get(row[at_kind], (math.inf,))[0]:
                least[row[at_kind]] = (d, row)
        return least

    print(f"가장 가까운 시설을 기억에서 (Python 으로 {len(small['near.nearby_facilities']):,} 줄을 다 돎): {cost(nearest, some(parcels)):.2f} ms")

    # The rows one key names, from a file that is a tree by its keys (SQLite), beside the same from the columns.
    tree = sqlite3.connect(N / "tree.sqlite")
    tree.executescript("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA cache_size = -200000; DROP TABLE IF EXISTS place; DROP TABLE IF EXISTS code;"
                       "CREATE TABLE place (place_id TEXT PRIMARY KEY, unit TEXT, scope TEXT, status TEXT, current_code TEXT, redirect_to TEXT, now_at TEXT) WITHOUT ROWID;"
                       "CREATE TABLE code (pnu TEXT PRIMARY KEY, place_id TEXT) WITHOUT ROWID;")
    began = time.time()
    # A twentieth of each, in the order of the keys, with the ones that are asked for among them.
    tree.executemany("INSERT OR IGNORE INTO place VALUES (?, ?, ?, ?, ?, ?, ?)", engine.execute("SELECT place_id, unit, scope, status, current_code, redirect_to, now_at FROM copy_0.place_current LIMIT 2000000").fetchall())
    tree.executemany("INSERT OR IGNORE INTO code VALUES (?, ?)", engine.execute("SELECT pnu, place_id FROM copy_0.place_of_code LIMIT 2000000").fetchall())
    tree.commit()
    asked = [[row[0]] for row in tree.execute("SELECT place_id FROM place ORDER BY random() LIMIT ?", [ROUNDS + 10])]
    numbered = [[row[0]] for row in tree.execute("SELECT pnu FROM code ORDER BY random() LIMIT ?", [ROUNDS + 10])]
    print(f"나무 모양 파일 (두 표의 첫 200만 줄씩, {time.time() - began:.0f} s 에 만듦, {(N / 'tree.sqlite').stat().st_size / 1e6:.0f} MB): "
          f"장소의 줄 {cost(lambda one: tree.execute('SELECT * FROM place WHERE place_id = ?', one).fetchall(), asked):.3f} ms, "
          f"번호의 장소 {cost(lambda one: tree.execute('SELECT place_id FROM code WHERE pnu = ?', one).fetchall(), numbered):.3f} ms")


if __name__ == "__main__":
    main()

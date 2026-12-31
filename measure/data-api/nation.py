"""The data API's files at the nation's size, every code, name and number made here: the tables, their order and their row
groups as the lanes write them (search_name_index_sync.rs, deals_sync.rs, nearby_facilities_sync.rs, factory_points_sync.sql).
usage: nation.py <directory> [share of the nation, 1.0]"""
import hashlib
import json
import pathlib
import sys
import time

import duckdb

OUT = pathlib.Path(sys.argv[1])
SHARE = float(sys.argv[2]) if len(sys.argv) > 2 else 1.0
ROOT = pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform"
NEWEST = 2026
# What production holds (its init's line, 2026-12-30): parcels, deals, facilities, factories.
PARCELS, ENDED, ROADS, STORES = 39_861_511, 6_000_000, 6_400_000, 900_000
DEALS = {"land": 11_400_000, "commercial": 2_400_000, "factory": 262_914}
FACTORIES, COMPLEXES = 194_087, 1_442
began = time.time()


def told(text):
    print(f"{time.time() - began:6.0f} s  {text}", flush=True)


def part(engine, name, table, select, order):
    """One part of the deals, named by its bytes as its record says."""
    folder = OUT / "deals-by-year"
    folder.mkdir(exist_ok=True)
    aside = folder / f"{name}.aside"
    engine.execute(f"ATTACH '{aside}' AS part (ROW_GROUP_SIZE 16384); CREATE TABLE part.{table} AS {select} ORDER BY {order}; DETACH part;")
    with aside.open("rb") as held:
        sha256 = hashlib.file_digest(held, "sha256").hexdigest()
    size = aside.stat().st_size
    aside.rename(folder / f"{sha256}.part")
    return {"key": f"{name}-{sha256}", "sha256": sha256, "bytes": size, "previous": None}


def parcels(engine):
    each = max(1, round(PARCELS * SHARE / 17_340))
    # 17 시도 of 15 시군구 of 14 읍면동, six of those with ten 리 each: 17,340 places a parcel's number can begin with. Each
    # 시도 is a square of the map, each 리 or 동 a square in it, about 2 km by 3.
    engine.execute("""
        CREATE TABLE leaf AS
        SELECT *, sigungu || lpad((101 + k)::VARCHAR, 3, '0') || CASE WHEN r = 0 THEN '00' ELSE (20 + r)::VARCHAR END AS code,
               126.2 + (i % 5) * 0.64 + ((j * 68 + n) % 32) * 0.02 AS west, 34.4 + (i // 5) * 0.95 + ((j * 68 + n) // 32) * 0.029 AS south
        FROM (SELECT i, j, k, r, (83 + i)::VARCHAR || lpad((110 + 10 * j)::VARCHAR, 3, '0') AS sigungu,
                     row_number() OVER (PARTITION BY i, j ORDER BY k, r) - 1 AS n
              FROM range(17) a(i), range(15) b(j), range(14) c(k), range(11) d(r) WHERE (k < 8 AND r = 0) OR (k >= 8 AND r > 0));""")
    engine.execute(f"""
        CREATE TABLE codes AS
        SELECT code || '1' || lpad((1 + m // 4)::VARCHAR, 4, '0') || lpad((m % 4)::VARCHAR, 4, '0') AS pnu, uuid()::VARCHAR AS place_id,
               round(south + random() * 0.029, 6) AS lat, round(west + random() * 0.02, 6) AS lon
        FROM leaf, range({each}) t(m);
        CREATE TABLE ended AS
        SELECT left(pnu, 11) || '9' || substr(pnu, 13, 3) || right(pnu, 4) AS pnu, uuid()::VARCHAR AS place_id, place_id AS there, random() < 0.7 AS historic
        FROM codes USING SAMPLE {max(1, round(ENDED * SHARE))} ROWS;""")
    told("parcels made")
    engine.execute(f"ATTACH '{OUT / 'parcels.duckdb'}' AS copy (ROW_GROUP_SIZE 16384);")
    engine.execute("CREATE TABLE copy.parcel_codes AS SELECT pnu, place_id, lat, lon FROM codes ORDER BY pnu;")
    told("parcel_codes")
    engine.execute("""
        CREATE TABLE copy.place_current AS SELECT * FROM (
          SELECT 'parcel' AS unit, left(pnu, 2) AS scope, place_id, 'current' AS status, pnu AS current_code, NULL::VARCHAR AS redirect_to,
                 NULL::VARCHAR AS now_at, 1::BIGINT AS version_seq FROM codes
          UNION ALL SELECT 'parcel', left(pnu, 2), place_id, CASE WHEN historic THEN 'historic' ELSE 'redirected' END, NULL,
                 CASE WHEN historic THEN NULL ELSE there END, CASE WHEN historic THEN there END, 2 FROM ended
          UNION ALL SELECT 'legal_dong', 'national', uuid()::VARCHAR, 'current', code, NULL, NULL, 1 FROM leaf) ORDER BY place_id;""")
    told("place_current")
    engine.execute("""
        CREATE TABLE copy.place_versions AS SELECT * FROM (
          SELECT 'parcel' AS unit, left(pnu, 2) AS scope, place_id, 1::BIGINT AS version_seq, 'current' AS status, pnu AS current_code,
                 NULL::VARCHAR AS redirect_to, 'release-2026-06' AS release_id, '2026-06-01T00:00:00Z' AS published_at, false AS removed FROM codes
          UNION ALL SELECT 'parcel', left(pnu, 2), place_id, 1, 'current', pnu, NULL, 'release-2026-06', '2026-06-01T00:00:00Z', false FROM ended WHERE random() < 0.1
          UNION ALL SELECT 'parcel', left(pnu, 2), place_id, 2, CASE WHEN historic THEN 'historic' ELSE 'redirected' END, NULL,
                 CASE WHEN historic THEN NULL ELSE there END, 'release-2026-09', '2026-09-01T00:00:00Z', false FROM ended) ORDER BY place_id, version_seq;""")
    told("place_versions")
    engine.execute("""
        CREATE TABLE copy.place_of_code AS SELECT * FROM (
          SELECT pnu, place_id, left(pnu, 5) AS place_unit, NULL::VARCHAR AS place_code_until FROM codes
          UNION ALL SELECT pnu, place_id, left(pnu, 5), '2026-08-01' FROM ended) ORDER BY pnu;
        CREATE TABLE copy.other_codes AS SELECT * FROM (
          SELECT left(code, 2) || '9' || substr(code, 4) AS code, code AS held FROM leaf
          UNION ALL SELECT left(code, 2) || '8' || substr(code, 4), code FROM leaf WHERE k < 6) ORDER BY code, held;
        CREATE TABLE copy.region_moves AS SELECT * FROM (
          SELECT left(code, 2) || '9' || substr(code, 4) AS code, code AS current_code, 'current' AS status FROM leaf
          UNION ALL SELECT left(code, 2) || '7' || substr(code, 4), NULL, 'split' FROM leaf WHERE k = 1) ORDER BY code;
        CREATE TABLE copy.regions AS SELECT * FROM (
          SELECT DISTINCT left(code, 2) || '00000000' AS code, '가상' || i || '도' AS name, '가상' || i || '도' AS full_name,
                 34.8 + (i // 5) * 0.95 AS lat, 126.5 + (i % 5) * 0.64 AS lon FROM leaf
          UNION ALL SELECT DISTINCT sigungu || '00000', '나' || j || '시', '가상' || i || '도 나' || j || '시', 34.8 + (i // 5) * 0.95, 126.5 + (i % 5) * 0.64 FROM leaf
          UNION ALL SELECT DISTINCT left(code, 8) || '00', '다' || k || CASE WHEN k < 8 THEN '동' ELSE '면' END,
                 '가상' || i || '도 나' || j || '시 다' || k || CASE WHEN k < 8 THEN '동' ELSE '면' END, min(south) OVER w, min(west) OVER w FROM leaf WINDOW w AS (PARTITION BY left(code, 8))
          UNION ALL SELECT code, '라' || r || '리', '가상' || i || '도 나' || j || '시 다' || k || '면 라' || r || '리', south, west FROM leaf WHERE r > 0) ORDER BY code;""")
    told("place_of_code and the regions")
    engine.execute(f"""
        CREATE TABLE copy.road_addresses AS
        SELECT left(pnu, 5) AS sigungu, '마' || (hash(pnu) % 700) || CASE WHEN hash(pnu) % 3 = 0 THEN '로' ELSE '번길' END AS road_name,
               1 + (hash(place_id) % 240)::INTEGER AS main_no, (hash(lat) % 6)::INTEGER AS sub_no, false AS underground, pnu, place_id
        FROM codes USING SAMPLE {max(1, round(ROADS * SHARE))} ROWS ORDER BY road_name, sigungu, main_no, sub_no, underground, pnu;""")
    # A boundary of 200 edges about the middle of every twelfth 리 or 동, about 500 m across.
    engine.execute(f"""
        CREATE TABLE complex AS SELECT 'complex-' || lpad(row_number() OVER (ORDER BY code)::VARCHAR, 5, '0') AS complex_id, code, south + 0.0145 AS lat, west + 0.01 AS lon
        FROM leaf WHERE (n + j) % 12 = 0 ORDER BY code LIMIT {COMPLEXES};
        CREATE TABLE copy.complex_edges AS
        SELECT complex_id, CASE WHEN ya <= yb THEN xa ELSE xb END AS x1, least(ya, yb) AS y1, CASE WHEN ya <= yb THEN xb ELSE xa END AS x2, greatest(ya, yb) AS y2
        FROM (SELECT complex_id, round(lon + 0.003 * cos(2 * pi() * t / 200), 7) AS xa, round(lat + 0.0025 * sin(2 * pi() * t / 200), 7) AS ya,
                     round(lon + 0.003 * cos(2 * pi() * (t + 1) / 200), 7) AS xb, round(lat + 0.0025 * sin(2 * pi() * (t + 1) / 200), 7) AS yb
              FROM complex, range(200) s(t)) WHERE ya <> yb ORDER BY floor(y1 * 50), complex_id;
        CREATE TABLE copy.complex_regions AS SELECT complex_id, code, false AS partial, true AS drawn FROM complex
        UNION ALL SELECT c.complex_id, l.code, false, true FROM complex c JOIN leaf l ON l.sigungu = left(c.code, 5) AND l.n IN (1, 2) AND l.code <> c.code;
        CREATE TABLE standing AS SELECT row_number() OVER () - 1 AS nth, * FROM codes USING SAMPLE {max(1000, round(1_500_000 * SHARE))} ROWS;
        DETACH copy;""")
    told(f"parcels.duckdb {(OUT / 'parcels.duckdb').stat().st_size:,} bytes")


def deals(engine):
    price = (ROOT / "config/deal-price.sql").read_text(encoding="utf-8")
    uses = "['계획관리지역', '일반공업지역', '생산관리지역', '농림지역', '자연녹지지역', '제2종일반주거지역', '일반상업지역', NULL]"
    zone = "[1, 0, 2, 3, 4, 5, 6, 7]"
    parts = {}
    spot = {}
    for kind, rows in DEALS.items():
        rows = max(5000, round(rows * SHARE))
        unit = "random() < 0.6" if kind == "commercial" else "random() < 0.15" if kind == "factory" else "false"
        # Twenty-one years, a 리 or 동 with ten times the deals of the next.
        engine.execute(f"""
            CREATE OR REPLACE TABLE deal AS SELECT *, {zone}[1 + u] AS zone, {price.replace('@land@', f"'{kind}' = 'land'")} FROM (
              SELECT l.code AS legal_dong_code, day AS deal_date, amount AS deal_amount_10k_krw, CASE WHEN whole THEN area END AS land_area_m2,
                     CASE WHEN '{kind}' <> 'land' THEN round(area / 3, 2) END AS building_area_m2,
                     CASE WHEN '{kind}' = 'land' THEN NULL WHEN whole THEN '일반' ELSE '집합' END AS building_type,
                     CASE WHEN '{kind}' = 'land' THEN NULL ELSE '제2종근린생활' END AS building_use, {uses}[1 + u] AS land_use,
                     CASE WHEN '{kind}' = 'land' THEN ['답', '전', '임야', '대'][1 + u % 4] END AS jimok, CASE WHEN '{kind}' <> 'land' THEN (1980 + u * 5)::INTEGER END AS build_year,
                     CASE WHEN whole THEN NULL ELSE (1 + u)::VARCHAR END AS floor, (1 + nth % 900) || CASE WHEN masked THEN '*' ELSE '-' || nth % 7 END AS jibun_raw,
                     CASE WHEN share THEN '지분' END AS share_dealing_type, u, nth, masked
              FROM (SELECT nth, DATE '2006-01-01' + (random() * 7665)::INTEGER AS day, (1000 + random() * 90000)::BIGINT AS amount, round(50 + random() * 3000, 2) AS area,
                           (random() * 7)::INTEGER AS u, random() < 0.15 AS share, random() < 0.7 AS masked, NOT ({unit}) AS whole, (17339 * random() * random())::INTEGER AS leaf
                    FROM range({rows}) t(nth)) d JOIN (SELECT code, row_number() OVER (ORDER BY hash(code)) - 1 AS leaf FROM leaf) l USING (leaf));""")
        columns = "legal_dong_code, deal_date, deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, building_use, land_use, jimok, build_year, floor, jibun_raw, share_dealing_type, zone, price_basis, sold, price_10k_krw_per_m2"
        for name, years in ((f"to-{NEWEST - 2}", f"<= {NEWEST - 2}"), (str(NEWEST - 1), f"= {NEWEST - 1}"), (str(NEWEST), f">= {NEWEST}")):
            parts[f"{kind}-{name}"] = part(engine, f"{kind}-{name}", kind, f"SELECT {columns} FROM deal WHERE year(deal_date) {years}", "legal_dong_code, deal_date DESC, nth")
            mapped = f"""SELECT '{kind}' AS kind, s.pnu, s.place_id, left(s.pnu, 10) AS legal_dong_code, d.deal_date, d.deal_amount_10k_krw, d.land_area_m2, d.building_area_m2, d.building_type,
                                d.share_dealing_type, s.lat, s.lon, CAST(floor((s.lon + 180) / 360 * 16384) AS INTEGER) AS x,
                                CAST(floor((1 - asinh(tan(radians(s.lat))) / pi()) / 2 * 16384) AS INTEGER) AS y, d.zone, d.price_basis, d.sold, d.price_10k_krw_per_m2
                         FROM deal d JOIN standing s ON s.nth = d.nth % (SELECT count(*) FROM standing) WHERE NOT masked AND year(deal_date) {years}"""
            parts[f"mapped-{kind}-{name}"] = part(engine, f"mapped-{kind}-{name}", "mapped", mapped, "x, y, pnu, deal_date DESC, deal_amount_10k_krw")
        spot[kind] = f"""SELECT '{kind}' AS kind, d.deal_date, d.deal_amount_10k_krw, d.land_area_m2, d.building_area_m2, d.building_type, d.building_use, d.land_use, d.jimok, d.build_year, d.floor, d.jibun_raw,
                                d.share_dealing_type, d.legal_dong_code, (CASE WHEN masked THEN 3 ELSE 1 END)::INTEGER AS candidates,
                                list_transform(range(CASE WHEN masked THEN 3 ELSE 1 END), lambda s: {{'candidate': (s + 1)::INTEGER, 'lots': 1::INTEGER, 'lat': c.lat + 0.0004 * s,
                                               'lon': c.lon + 0.0008 * s, 'official': s = 0}}) AS spots, d.zone, d.price_basis, d.sold, d.price_10k_krw_per_m2
                         FROM deal d JOIN complex c ON c.code = d.legal_dong_code"""
        engine.execute(f"CREATE TABLE spot_{kind} AS {spot[kind]}")
        told(f"{kind}: {rows:,} deals")
    parts["placed"] = part(engine, "placed", "placed", " UNION ALL ".join(f"SELECT * FROM spot_{kind}" for kind in DEALS), "kind, legal_dong_code, deal_date DESC, deal_amount_10k_krw")
    (OUT / "deals-by-year/parts.json").write_text(json.dumps({"parts": parts}))
    told(f"deals-by-year {sum(record['bytes'] for record in parts.values()):,} bytes")


def beside(engine):
    engine.execute(f"""
        ATTACH '{OUT / 'nearby.duckdb'}' AS near;
        CREATE TABLE near.nearby_facilities AS SELECT kind, kind || lpad(nth::VARCHAR, 6, '0') AS row_key, '바' || nth || kind AS name,
               CASE kind WHEN 'school' THEN ['초등학교', '중학교', '고등학교'][1 + nth % 3] WHEN 'university' THEN '대학교' END AS detail,
               round(34.4 + random() * 3.8, 6) AS lat, round(126.2 + random() * 3.2, 6) AS lon
        FROM (VALUES ('school', 12004), ('highway_access_point', 718), ('railway_station', 203), ('subway_station', 898), ('airport', 14), ('university', 1265)) k(kind, held), LATERAL range(held) r(nth)
        ORDER BY kind, row_key;
        CREATE TABLE near.nearby_stores AS SELECT lat, lon, (1 + hash(pnu) % 6)::BIGINT AS stores FROM codes USING SAMPLE {max(1, round(STORES * SHARE))} ROWS ORDER BY lat, lon;
        CREATE TABLE near.nearby_highway_access_points AS SELECT sigungu, '사' || n % 40 || '선' AS route_name, '아' || n || ' IC' AS facility_name
        FROM (SELECT DISTINCT sigungu FROM leaf), range(3) t(n) ORDER BY ALL;
        DETACH near;
        ATTACH '{OUT / 'factory-points.duckdb'}' AS points_file;
        CREATE TABLE points_file.factory_points AS SELECT CASE WHEN nth % 9 = 0 THEN NULL ELSE lpad((10000 + (nth * 7919) % 1200 * 10)::VARCHAR, 5, '0') END AS industry, pnu, lat, lon,
               (nth % 4)::TINYINT AS size, nth % 3 = 0 AS in_complex, 1::INTEGER AS factories
        FROM standing WHERE nth < {max(1, round(FACTORIES * SHARE))} ORDER BY industry NULLS FIRST, pnu, size, in_complex;
        CREATE TABLE points_file.factory_regions AS SELECT code, 3::INTEGER AS unknown_industry, 1::INTEGER AS unplaced FROM
          (SELECT DISTINCT left(code, 8) || '00' AS code FROM leaf UNION SELECT DISTINCT sigungu || '00000' FROM leaf UNION SELECT DISTINCT left(code, 2) || '00000000' FROM leaf) ORDER BY 1;
        DETACH points_file;""")
    told("nearby and factory points")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    work = OUT / "work.duckdb"
    engine = duckdb.connect(str(work))
    engine.execute(f"SET preserve_insertion_order = false; SET memory_limit = '{'11GB' if SHARE > 0.1 else '1GB'}'; SET temp_directory = '{OUT / 'spill'}'; SELECT setseed(0.5);")
    parcels(engine)
    deals(engine)
    beside(engine)
    for name in ("parcels", "nearby", "factory-points"):
        path = OUT / f"{name}.duckdb"
        with path.open("rb") as held:
            sha256 = hashlib.file_digest(held, "sha256").hexdigest()
        path.with_suffix(".json").write_text(json.dumps({"key": f"{name}-{sha256}", "sha256": sha256, "bytes": path.stat().st_size, "previous": None}))
    # What the questions are made of.
    engine.execute(f"""COPY (SELECT * FROM standing USING SAMPLE 40000 ROWS) TO '{OUT / 'ask-parcels.json'}' (ARRAY true);
                       COPY (SELECT * FROM leaf) TO '{OUT / 'ask-leaves.json'}' (ARRAY true); COPY (SELECT * FROM complex) TO '{OUT / 'ask-complexes.json'}' (ARRAY true);
                       COPY (SELECT * FROM ended USING SAMPLE 5000 ROWS) TO '{OUT / 'ask-ended.json'}' (ARRAY true);""")
    engine.close()
    work.unlink()
    told("done")


main()

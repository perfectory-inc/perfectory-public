"""The data API's files at the nation's size, every code, name and number made here: the tables, their order and their row
groups as the lanes write them (search_name_index_sync.rs, deals_sync.rs, nearby_facilities_sync.rs, factory_points_sync.sql).
usage: nation.py <directory> [share of the nation, 1.0]"""
import hashlib
import json
import math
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
    # 17 시도 of 15 시군구 of 14 읍면동, six of those with ten 리 each: 17,340 places a parcel's number can begin with. Each
    # 시도 is a square of the map, each 리 or 동 a square in it, about 2 km by 3. Every row of the four large tables is worked
    # out from its own place in the order, so nothing is sorted: a place's id begins with its place among all ids, and `mix`
    # says which parcel, ended parcel or 리 has it.
    leaves = 2_040
    each, gone = (max(4, round(rows * SHARE / leaves)) for rows in (PARCELS, ENDED))
    held, ended = each * leaves, gone * leaves
    places = held + ended + leaves
    mix = next(step for step in range(round(places * 0.618), places) if math.gcd(step, places) == 1)
    back = pow(mix, -1, places)
    engine.execute(f"""
        CREATE MACRO code_at(leaf) AS (83 + leaf // 1020)::VARCHAR || (110 + 10 * (leaf // 68 % 15))::VARCHAR ||
          CASE WHEN leaf % 68 < 8 THEN (101 + leaf % 68)::VARCHAR || '00' ELSE (109 + (leaf % 68 - 8) // 10)::VARCHAR || (21 + (leaf % 68 - 8) % 10)::VARCHAR END;
        CREATE MACRO moved(code, one, two) AS left(code, 2) || CASE WHEN substr(code, 3, 1) = '1' THEN one ELSE two END || substr(code, 4);
        CREATE MACRO west_at(leaf) AS 126.2::DOUBLE + (leaf // 1020 % 5) * 0.64 + (leaf % 1020 % 32) * 0.02;
        CREATE MACRO south_at(leaf) AS 34.4::DOUBLE + (leaf // 1020 // 5) * 0.95 + (leaf % 1020 // 32) * 0.029;
        CREATE MACRO pnu_at(leaf, lot) AS code_at(leaf) || '1' || lpad((1 + lot // 4)::VARCHAR, 4, '0') || lpad((lot % 4)::VARCHAR, 4, '0');
        CREATE MACRO gone_at(leaf, lot) AS code_at(leaf) || '19' || lpad((1 + lot // 4)::VARCHAR, 3, '0') || lpad((lot % 4)::VARCHAR, 4, '0');
        CREATE MACRO id_at(g) AS lpad(lower(to_hex(g * 4294967296 // {places})), 8, '0') || '-' || substr(md5(g::VARCHAR), 1, 4) || '-7' || substr(md5(g::VARCHAR), 5, 3) || '-8' ||
          substr(md5(g::VARCHAR), 8, 3) || '-' || substr(md5(g::VARCHAR), 11, 12);
        CREATE MACRO id_of(t) AS id_at(t * {back} % {places});
        CREATE TABLE leaf AS SELECT leaf // 1020 AS i, leaf // 68 % 15 AS j, CASE WHEN leaf % 68 < 8 THEN leaf % 68 ELSE 8 + (leaf % 68 - 8) // 10 END AS k,
               CASE WHEN leaf % 68 < 8 THEN 0 ELSE 1 + (leaf % 68 - 8) % 10 END AS r, left(code_at(leaf), 5) AS sigungu, leaf % 68 AS n, code_at(leaf) AS code,
               west_at(leaf) AS west, south_at(leaf) AS south FROM range({leaves}) l(leaf);
        CREATE TABLE line AS SELECT i FROM range({places}) l(i);
        SET preserve_insertion_order = true;""")
    engine.execute(f"ATTACH '{OUT / 'parcels.duckdb'}' AS copy (ROW_GROUP_SIZE 16384);")
    engine.execute(f"""
        CREATE TABLE copy.parcel_codes AS
        SELECT pnu_at(i // {each}, i % {each}) AS pnu, id_of(i) AS place_id, round(south_at(i // {each}) + hash(i) % 100003 / 100003 * 0.029, 6) AS lat,
               round(west_at(i // {each}) + hash(-i) % 100003 / 100003 * 0.02, 6) AS lon FROM line WHERE i < {held};""")
    told("parcel_codes")
    # t < held: a parcel; then the ended ones; then the 리 and 동.
    known = f"""SELECT *, id_at(g) AS place_id, t >= {held} AND t < {held + ended} AS over, hash(t) % 10 < 7 AS historic,
                       CASE WHEN t < {held} THEN pnu_at(t // {each}, t % {each}) WHEN t < {held + ended} THEN gone_at((t - {held}) // {gone}, (t - {held}) % {gone})
                            ELSE code_at(t - {held + ended}) END AS code,
                       CASE WHEN t >= {held} AND t < {held + ended} THEN id_of((t - {held}) // {gone} * {each} + (t - {held}) % {gone}) END AS there
                FROM (SELECT i AS g, i * {mix} % {places} AS t FROM line)"""
    engine.execute(f"""
        CREATE TABLE copy.place_current AS
        SELECT CASE WHEN t < {held + ended} THEN 'parcel' ELSE 'legal_dong' END AS unit, CASE WHEN t < {held + ended} THEN left(code, 2) ELSE 'national' END AS scope, place_id,
               CASE WHEN NOT over THEN 'current' WHEN historic THEN 'historic' ELSE 'redirected' END AS status, CASE WHEN NOT over THEN code END AS current_code,
               CASE WHEN NOT historic THEN there END AS redirect_to, CASE WHEN historic THEN there END AS now_at, (CASE WHEN over THEN 2 ELSE 1 END)::BIGINT AS version_seq
        FROM ({known});""")
    told("place_current")
    engine.execute(f"""
        CREATE TABLE copy.place_versions AS
        SELECT 'parcel' AS unit, left(code, 2) AS scope, place_id, version_seq, CASE WHEN version_seq = 1 THEN 'current' WHEN historic THEN 'historic' ELSE 'redirected' END AS status,
               CASE WHEN version_seq = 1 THEN code END AS current_code, CASE WHEN version_seq = 2 AND NOT historic THEN there END AS redirect_to,
               CASE WHEN version_seq = 1 THEN 'release-2026-06' ELSE 'release-2026-09' END AS release_id,
               CASE WHEN version_seq = 1 THEN '2026-06-01T00:00:00Z' ELSE '2026-09-01T00:00:00Z' END AS published_at, false AS removed
        FROM (SELECT *, unnest(CASE WHEN NOT over THEN [1] WHEN hash(-t) % 10 = 0 THEN [1, 2] ELSE [2] END)::BIGINT AS version_seq FROM ({known}) WHERE t < {held + ended});""")
    told("place_versions")
    engine.execute(f"""
        CREATE TABLE copy.place_of_code AS
        SELECT CASE WHEN lot < {each} THEN pnu_at(leaf, lot) ELSE gone_at(leaf, lot - {each}) END AS pnu,
               id_of(CASE WHEN lot < {each} THEN leaf * {each} + lot ELSE {held} + leaf * {gone} + lot - {each} END) AS place_id, left(code_at(leaf), 5) AS place_unit,
               CASE WHEN lot >= {each} THEN '2026-08-01' END AS place_code_until
        FROM (SELECT i // {each + gone} AS leaf, i % {each + gone} AS lot FROM line WHERE i < {held + ended});
        SET preserve_insertion_order = false;
        CREATE TABLE ended AS SELECT gone_at(e // {gone}, e % {gone}) AS pnu, id_of({held} + e) AS place_id, id_of(e // {gone} * {each} + e % {gone}) AS there, hash({held} + e) % 10 < 7 AS historic
        FROM (SELECT hash(x) % {ended} AS e FROM range(5000) r(x));""")
    engine.execute("""
        CREATE TABLE copy.other_codes AS SELECT * FROM (
          SELECT moved(code, '9', '8') AS code, code AS held FROM leaf
          UNION ALL SELECT moved(code, '7', '6'), code FROM leaf WHERE k < 6) ORDER BY code, held;
        CREATE TABLE copy.region_moves AS SELECT * FROM (
          SELECT moved(code, '9', '8') AS code, code AS current_code, 'current' AS status FROM leaf
          UNION ALL SELECT moved(code, '5', '4'), NULL, 'split' FROM leaf WHERE k = 1) ORDER BY code;
        CREATE TABLE copy.regions AS SELECT * FROM (
          SELECT DISTINCT left(code, 2) || '00000000' AS code, '가상' || i || '도' AS name, '가상' || i || '도' AS full_name,
                 34.8::DOUBLE + (i // 5) * 0.95 AS lat, 126.5::DOUBLE + (i % 5) * 0.64 AS lon FROM leaf
          UNION ALL SELECT DISTINCT sigungu || '00000', '나' || j || '시', '가상' || i || '도 나' || j || '시', 34.8::DOUBLE + (i // 5) * 0.95, 126.5::DOUBLE + (i % 5) * 0.64 FROM leaf
          UNION ALL SELECT DISTINCT left(code, 8) || '00', '다' || k || CASE WHEN k < 8 THEN '동' ELSE '면' END,
                 '가상' || i || '도 나' || j || '시 다' || k || CASE WHEN k < 8 THEN '동' ELSE '면' END, min(south) OVER w, min(west) OVER w FROM leaf WINDOW w AS (PARTITION BY left(code, 8))
          UNION ALL SELECT code, '라' || r || '리', '가상' || i || '도 나' || j || '시 다' || k || '면 라' || r || '리', south, west FROM leaf WHERE r > 0) ORDER BY code;""")
    told("place_of_code and the regions")
    engine.execute(f"""
        CREATE TABLE copy.road_addresses AS
        SELECT left(pnu, 5) AS sigungu, '마' || (hash(pnu) % 700) || CASE WHEN hash(pnu) % 3 = 0 THEN '로' ELSE '번길' END AS road_name,
               1 + (hash(place_id) % 240)::INTEGER AS main_no, (hash(lat) % 6)::INTEGER AS sub_no, false AS underground, pnu, place_id
        FROM copy.parcel_codes WHERE hash(place_id) % 100000 < {round(100000 * ROADS / PARCELS)} ORDER BY road_name, sigungu, main_no, sub_no, underground, pnu;""")
    # A boundary of 200 edges about the middle of every twelfth 리 or 동, about 500 m across.
    engine.execute(f"""
        CREATE TABLE complex AS SELECT 'complex-' || lpad(row_number() OVER (ORDER BY code)::VARCHAR, 5, '0') AS complex_id, code, south + 0.0145 AS lat, west + 0.01 AS lon
        FROM leaf WHERE (n + j) % 12 = 0 ORDER BY code LIMIT {COMPLEXES};
        CREATE TABLE copy.complex_edges AS
        SELECT complex_id, CASE WHEN ya <= yb THEN xa ELSE xb END AS x1, least(ya, yb) AS y1, CASE WHEN ya <= yb THEN xb ELSE xa END AS x2, greatest(ya, yb) AS y2
        FROM (SELECT complex_id, round(lon + 0.003 * cos(2 * pi() * t / 200), 7) AS xa, round(lat + 0.0025 * sin(2 * pi() * t / 200), 7) AS ya,
                     round(lon + 0.003 * cos(2 * pi() * (t + 1) / 200), 7) AS xb, round(lat + 0.0025 * sin(2 * pi() * (t + 1) / 200), 7) AS yb
              FROM complex, range(200) s(t)) WHERE ya <> yb ORDER BY floor(y1 * 50), complex_id;
        CREATE TABLE copy.complex_regions AS SELECT complex_id, code, false AS partial, true AS drawn FROM (
          SELECT complex_id, code, 0 AS pos FROM complex
          UNION ALL SELECT c.complex_id, l.code, 1 FROM complex c JOIN leaf l ON l.sigungu = left(c.code, 5) AND l.n IN (1, 2) AND l.code <> c.code)
        ORDER BY complex_id, pos, code;
        CREATE TABLE standing AS SELECT row_number() OVER (ORDER BY hash(place_id)) - 1 AS nth, * FROM copy.parcel_codes WHERE hash(pnu) % 100000 < {round(100000 * 1_500_000 / PARCELS)};
        CREATE TABLE stores AS SELECT lat, lon, (1 + hash(pnu) % 6)::BIGINT AS stores FROM copy.parcel_codes WHERE hash(lat) % 100000 < {round(100000 * STORES / PARCELS)};
        DETACH copy;""")
    told(f"parcels.duckdb {(OUT / 'parcels.duckdb').stat().st_size:,} bytes")


def deals(engine):
    price = (ROOT / "config/deal-price.sql").read_text(encoding="utf-8")
    uses = "['계획관리지역', '일반공업지역', '생산관리지역', '농림지역', '자연녹지지역', '제2종일반주거지역', '일반상업지역', NULL]"
    zone = "[1, 0, 2, 3, 4, 5, 6, 7]"
    parts = {}
    spot = {}
    # Written out: a count inside the join's own condition makes it compare every pair.
    lots = engine.execute("SELECT count(*) FROM standing").fetchone()[0]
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
                           (random() * 7)::INTEGER AS u, random() < 0.15 AS share, random() < 0.7 AS masked, NOT ({unit}) AS whole, (2039 * random() * random())::INTEGER AS leaf
                    FROM range({rows}) t(nth)) d JOIN (SELECT code, row_number() OVER (ORDER BY hash(code)) - 1 AS leaf FROM leaf) l USING (leaf));""")
        columns = "legal_dong_code, deal_date, deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, building_use, land_use, jimok, build_year, floor, jibun_raw, share_dealing_type, zone, price_basis, sold, price_10k_krw_per_m2"
        for name, years in ((f"to-{NEWEST - 2}", f"<= {NEWEST - 2}"), (str(NEWEST - 1), f"= {NEWEST - 1}"), (str(NEWEST), f">= {NEWEST}")):
            parts[f"{kind}-{name}"] = part(engine, f"{kind}-{name}", kind, f"SELECT {columns} FROM deal WHERE year(deal_date) {years}", "legal_dong_code, deal_date DESC, nth")
            mapped = f"""SELECT '{kind}' AS kind, s.pnu, s.place_id, left(s.pnu, 10) AS legal_dong_code, d.deal_date, d.deal_amount_10k_krw, d.land_area_m2, d.building_area_m2, d.building_type,
                                d.share_dealing_type, s.lat, s.lon, CAST(floor((s.lon + 180) / 360 * 16384) AS INTEGER) AS x,
                                CAST(floor((1 - asinh(tan(radians(s.lat))) / pi()) / 2 * 16384) AS INTEGER) AS y, d.zone, d.price_basis, d.sold, d.price_10k_krw_per_m2
                         FROM deal d JOIN standing s ON s.nth = d.nth % {lots} WHERE NOT masked AND year(deal_date) {years}"""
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
        CREATE TABLE near.nearby_stores AS SELECT * FROM stores ORDER BY lat, lon;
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
                       COPY (SELECT * FROM ended) TO '{OUT / 'ask-ended.json'}' (ARRAY true);""")
    (OUT / "ask-shape.json").write_text(json.dumps({"each": max(4, round(PARCELS * SHARE / 2_040))}))
    engine.close()
    work.unlink()
    told("done")


main()

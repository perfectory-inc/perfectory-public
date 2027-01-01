"""What the lane of the parcels' places leaves of a part of the nation, twice, all of it synthetic: the release before, and
one in which a land in five hundred goes by another number. usage: check-rows.py <directory> <lands in millions>"""
import pathlib
import sys
import time

import duckdb

to, millions = pathlib.Path(sys.argv[1]), float(sys.argv[2])
to.mkdir(parents=True, exist_ok=True)
db = duckdb.connect(str(to / "work.duckdb"))
db.execute("SET memory_limit='9GB'")
db.execute(f"SET temp_directory='{to.as_posix()}/spill'")
began = time.time()
# Towns of 100 to 1,500 lands, as many as make the millions, and one of 25,700, the most a town of the nation has.
towns = int(millions * 1_000_000 / 835)
db.execute(f"""
CREATE TABLE lands AS
WITH towns AS (
  SELECT i, (11 + i % 17)::VARCHAR || lpad(((i * 7919) % 100000000)::VARCHAR, 8, '0') AS town,
         CASE WHEN i = 0 THEN 25700 ELSE 100 + hash(i) % 1401 END::BIGINT AS lands
  FROM range({towns}) t(i)),
named AS (SELECT town, n, md5(town || '/' || n) AS h FROM towns, LATERAL (SELECT unnest(range(lands)) AS n))
SELECT town AS born_in,
       substr(h, 1, 8) || '-' || substr(h, 9, 4) || '-5' || substr(h, 14, 3) || '-8' || substr(h, 18, 3) || '-' || substr(h, 21, 12) AS place_id,
       town || '1' || lpad((n // 9 + 1)::VARCHAR, 4, '0') || lpad((n % 9)::VARCHAR, 4, '0') AS first,
       hash(h) AS r
FROM named""")
print("lands", db.execute("SELECT count(*) FROM lands").fetchone()[0], f"{time.time() - began:.0f} s", flush=True)
for release, pnu in (("1", "first"), ("2", "CASE WHEN r % 500 = 0 THEN substr(first, 1, 11) || '9' || substr(first, 13) ELSE first END")):
    db.execute(f"CREATE OR REPLACE TABLE now AS SELECT *, {pnu} AS pnu FROM lands")
    numbers = ("SELECT first AS key, * EXCLUDE (first) FROM now" if release == "1" else
               "SELECT first AS key, * EXCLUDE (first) FROM now UNION ALL SELECT pnu AS key, * EXCLUDE (first) FROM now WHERE pnu <> first")
    for name, query in {
        "place": """SELECT born_in || place_id AS key, printf('{"place_id":"%s","status":"standing","pnu":"%s","numbers":[{"pnu":"%s","from":"2024-01-18","until":null}],"lon":%.6f,"lat":%.6f,"now_at":null}', place_id, pnu, pnu, 127.123 + (r % 1000) / 1000000.0, 36.123 + (r % 997) / 1000000.0) AS value, false AS other_source FROM now""",
        "number": f"SELECT key, born_in, place_id, CASE WHEN pnu = key THEN '' ELSE pnu END AS pnu, 'standing' AS status, '' AS now_at FROM ({numbers})",
        "id": "SELECT place_id AS key, born_in, '' AS place_id FROM now",
    }.items():
        for sido in (range(11, 28) if name != "id" else ("",)):
            where = f"WHERE starts_with(key, '{sido}')" if name != "id" else ""
            db.execute(f"COPY (SELECT * FROM ({query}) {where} ORDER BY key) TO '{(to / f'{release}-{name}-{sido}').as_posix()}.parquet' (FORMAT parquet, COMPRESSION zstd, ROW_GROUP_SIZE 10240)")
    print(f"release {release} {time.time() - began:.0f} s", flush=True)
counts = db.execute("SELECT substr(first, 1, 2), count(*) FROM lands GROUP BY 1 ORDER BY 1").fetchall()
(to / "standing.txt").write_text("".join(f"{sido} {count}\n" for sido, count in counts), encoding="utf-8")
db.close()
(to / "work.duckdb").unlink()

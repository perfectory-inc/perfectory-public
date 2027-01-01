"""Puts rows into the catalog's tables, in the matching image: its DuckDB, with the release's extension files."""

import json
import sys
import tempfile

import duckdb

given = json.load(sys.stdin)
db = duckdb.connect()
for name in ("httpfs", "avro", "iceberg"):
    db.execute(f"LOAD '{sys.argv[1]}/{name}.duckdb_extension'")
db.execute(f"CREATE SECRET lake (TYPE ICEBERG, CLIENT_ID '{given['client_id']}', CLIENT_SECRET '{given['client_secret']}', "
           f"OAUTH2_SERVER_URI '{given['token_uri']}', OAUTH2_SCOPE '{given['scope']}')")
db.execute(f"ATTACH '{given['warehouse']}' AS lake (TYPE ICEBERG, ENDPOINT '{given['catalog_uri']}', SECRET lake)")
for table, rows in given["rows"].items():
    with tempfile.NamedTemporaryFile("w", suffix=".json", encoding="utf-8") as file:
        json.dump(rows, file)
        file.flush()
        db.execute(f"INSERT INTO lake.{table} BY NAME SELECT * FROM read_json('{file.name}', format = 'array')")
for table, (current, rule) in given["currents"].items():
    held = rule.format(columns="* EXCLUDE (foundation_current_rank)", source=f"lake.{table}", filter="true")
    [(gone,)] = db.execute(f"SELECT count(*) FROM (FROM lake.{current} EXCEPT ALL ({held}))").fetchall()
    assert not gone, f"{gone} rows of {current} are others now: only rows of new keys are put beside those of a run"
    db.execute(f"INSERT INTO lake.{current} BY NAME FROM ({held}) EXCEPT ALL FROM lake.{current}")
    [(head,), (stands,)] = [db.execute(f"SELECT snapshot_id FROM iceberg_snapshots(lake.{each}) ORDER BY sequence_number DESC LIMIT 1"
                                       ).fetchone() for each in (table, current)]
    db.execute(f"CALL set_iceberg_table_properties(lake.{current}, {{'foundation.current-of-snapshot': '{head}', "
               f"'foundation.current-snapshot': '{stands}'}})")
    if "land_forest" in table or "land_characteristic" in table:
        for name, q in {
            "history": f"SELECT source_snapshot_id, row_state, count(*), min(pnu), max(pnu) FROM lake.{table} GROUP BY ALL ORDER BY ALL",
            "held": f"SELECT source_snapshot_id, count(*) FROM ({held}) GROUP BY ALL ORDER BY ALL",
            "current": f"SELECT source_snapshot_id, count(*) FROM lake.{current} GROUP BY ALL ORDER BY ALL",
            "at stands": f"SELECT source_snapshot_id, count(*) FROM lake.{current} AT (VERSION => {stands}) GROUP BY ALL ORDER BY ALL",
            "snapshots of history": f"SELECT sequence_number, snapshot_id, timestamp_ms FROM iceberg_snapshots(lake.{table}) ORDER BY 1",
            "snapshots of current": f"SELECT sequence_number, snapshot_id, timestamp_ms FROM iceberg_snapshots(lake.{current}) ORDER BY 1",
            "files of current": f"SELECT * FROM iceberg_metadata(lake.{current})",
            "properties": f"SELECT * FROM iceberg_table_properties(lake.{current})",
        }.items():
            try: said = db.execute(q).fetchall()
            except Exception as error: said = repr(error)[:300]
            print("DIAG", table, name, str(said)[:2500], flush=True)
        print("DIAG", table, "head", head, "stands", stands, "given", len(given["rows"][table]), flush=True)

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

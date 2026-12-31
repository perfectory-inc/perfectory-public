"""What the floor's questions are made of, from the nation's own files. usage: asks.py <nation directory> <out.json>"""
import json
import pathlib
import sys

import duckdb

NATION = pathlib.Path(sys.argv[1])
near, copy = (duckdb.connect(str(NATION / name), read_only=True) for name in ("nearby.duckdb", "parcels.duckdb"))
asks = {
    "parcels": [{"pnu": one["pnu"], "place_id": one["place_id"]} for one in json.loads((NATION / "ask-parcels.json").read_text())],
    "ended": [one["place_id"] for one in json.loads((NATION / "ask-ended.json").read_text())],
    "regions": [dict(zip(("code", "name", "full_name", "lat", "lon"), row, strict=True)) for row in copy.execute("SELECT code, name, full_name, lat, lon FROM regions ORDER BY code").fetchall()],
    "edges": copy.execute("SELECT complex_id, x1, y1, x2, y2 FROM complex_edges ORDER BY complex_id").fetchall(),
    "facilities": near.execute("SELECT kind, name, coalesce(detail, ''), lat, lon FROM nearby_facilities").fetchall(),
    "stores": near.execute("SELECT lat, lon, stores FROM nearby_stores ORDER BY lat, lon").fetchall(),
    "roads": copy.execute("SELECT road_name, sigungu, main_no FROM road_addresses USING SAMPLE 20000 ROWS").fetchall(),
}
pathlib.Path(sys.argv[2]).write_text(json.dumps(asks, ensure_ascii=False), encoding="utf-8")
print({name: len(held) for name, held in asks.items()})

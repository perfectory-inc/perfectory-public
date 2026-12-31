"""The large tables of the nation's copy as files of sorted rows read a block at a time, with the first key of each block beside
them. usage: blocks.py <nation directory> <out directory> <arrow|parquet> <rows a block> <none|lz4|zstd> [table ...]"""
import json
import pathlib
import sys
import time

import duckdb
import pyarrow as pa
import pyarrow.parquet as pq

NATION, OUT, FORMAT, ROWS, CODEC = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3], int(sys.argv[4]), sys.argv[5]
GROUP = 131_072


def raw(column, of=""):
    return f"unhex(replace({of}{column}, '-', '')) AS {column}"


# A sixteenth of the places at a time where they are joined: the ids begin evenly.
PARTS = [f"place_id >= '{first:x}'" + (f" AND place_id < '{first + 1:x}'" if first < 15 else "") for first in range(16)]
# Of each: its rows in the order of its key, the key, and the columns whose values repeat.
TABLES = {
    "place": (f"SELECT {raw('place_id')}, unit, scope, status, current_code, {raw('redirect_to')}, {raw('now_at')} FROM place_current", ["place_id"], ["unit", "scope", "status"]),
    "version": (f"SELECT {raw('place_id')}, version_seq, status, current_code, {raw('redirect_to')}, release_id, published_at, removed FROM place_versions", ["place_id"], ["status", "release_id", "published_at"]),
    "number": (f"SELECT pnu, {raw('place_id')} FROM place_of_code", ["pnu"], []),
    "point": (f"SELECT pnu, {raw('place_id')}, lat, lon FROM parcel_codes", ["pnu"], []),
    "road": (f"SELECT road_name, sigungu, main_no, sub_no, underground, pnu, {raw('place_id')} FROM road_addresses", ["road_name", "sigungu"], ["road_name", "sigungu"]),
    "deal": ("""SELECT legal_dong_code, deal_date, CAST(deal_amount_10k_krw AS BIGINT) AS deal_amount_10k_krw, CAST(land_area_m2 AS DOUBLE) AS land_area_m2, land_use, jimok, jibun_raw, share_dealing_type,
                       CAST(zone AS INTEGER) AS zone, sold, CAST(price_10k_krw_per_m2 AS DOUBLE) AS price_10k_krw_per_m2 FROM deal ORDER BY legal_dong_code, deal_date DESC""",
             ["legal_dong_code"], ["legal_dong_code", "land_use", "jimok", "share_dealing_type", "sold"]),
    # What a place's answer needs in one row: its point as whole millionths, its one version's release, and whether it has more.
    "whole": (f"""SELECT {raw('place_id', 'p.')}, p.unit, p.scope, p.status, p.current_code, {raw('redirect_to', 'p.')}, {raw('now_at', 'p.')}, CAST(round(c.lat * 1e6) AS INTEGER) AS lat, CAST(round(c.lon * 1e6) AS INTEGER) AS lon,
                        v.release_id, v.published_at, v.versions
                 FROM (FROM place_current WHERE @part@) p LEFT JOIN (FROM parcel_codes WHERE @part@) c ON c.pnu = p.current_code AND c.place_id = p.place_id
                      LEFT JOIN (SELECT place_id, any_value(release_id) AS release_id, any_value(published_at) AS published_at, CAST(count(*) AS INTEGER) AS versions
                                 FROM place_versions WHERE @part@ GROUP BY place_id) v ON v.place_id = p.place_id
                 ORDER BY p.place_id""", ["place_id"], ["unit", "scope", "status", "release_id", "published_at", "versions"]),
    "earlier": (f"""SELECT {raw('place_id')}, version_seq, status, current_code, {raw('redirect_to')}, release_id, published_at, removed FROM place_versions
                    WHERE @part@ AND place_id IN (SELECT place_id FROM place_versions WHERE @part@ GROUP BY place_id HAVING count(*) > 1) ORDER BY place_id, version_seq""", ["place_id"], ["status", "release_id", "published_at"]),
}


def said(batch, key, at):
    return "\t".join(value.hex() if isinstance(value := batch.column(name)[at].as_py(), bytes) else str(value) for name in key)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    engine = duckdb.connect(str(NATION / "parcels.duckdb"), read_only=True)
    engine.execute(f"SET preserve_insertion_order = true; SET temp_directory = '{OUT}/aside'")
    parts = json.loads((NATION / "deals-by-year/parts.json").read_text())["parts"]
    lands = [name for name in parts if name.startswith("land-")]
    for nth, name in enumerate(lands):
        engine.execute(f"ATTACH '{NATION}/deals-by-year/{parts[name]['sha256']}.part' AS land{nth} (READ_ONLY)")
    engine.execute("CREATE TEMP VIEW deal AS " + " UNION ALL ".join(f"SELECT * FROM land{nth}.land" for nth in range(len(lands))))
    for name in sys.argv[6:] or TABLES:
        select, key, repeated = TABLES[name]
        began = time.time()
        parts = [select.replace("@part@", part) for part in PARTS] if "@part@" in select else [select]
        found = engine.sql(parts[0]).to_arrow_reader(ROWS * 64).schema
        ids = {field.name for field in found if pa.types.is_binary(field.type)}
        schema = pa.schema([pa.field(field.name, pa.binary(16) if field.name in ids else field.type) for field in found])
        firsts, held, path = [], None, OUT / f"{name}.{FORMAT}"
        if FORMAT == "arrow":
            writer = pa.ipc.new_file(str(path), schema, options=pa.ipc.IpcWriteOptions(compression=None if CODEC == "none" else CODEC))
        else:
            writer = pq.ParquetWriter(str(path), schema, compression=CODEC, use_dictionary=repeated, write_statistics=key, write_page_index=True, max_rows_per_page=ROWS, write_batch_size=ROWS, data_page_size=1 << 26)

        def write(batch):
            firsts.extend(said(batch, key, at) for at in range(0, batch.num_rows, ROWS))
            if FORMAT == "arrow":
                for at in range(0, batch.num_rows, ROWS):
                    writer.write_batch(batch.slice(at, ROWS))
            else:
                writer.write_table(pa.Table.from_batches([batch]), row_group_size=GROUP)

        for batch in (batch for part in parts for batch in engine.sql(part).to_arrow_reader(ROWS * 64)):
            batch = pa.record_batch([column.cast(field.type) if field.name in ids else column for column, field in zip(batch.columns, schema, strict=True)], schema=schema)
            # Row groups of one size, whatever the engine hands over at a time.
            held = batch if held is None else pa.concat_batches([held, batch])
            whole = held.num_rows // GROUP * GROUP
            if whole:
                write(held.slice(0, whole))
                held = held.slice(whole) if whole < held.num_rows else None
        if held is not None:
            write(held)
        writer.close()
        (OUT / f"{name}.keys").write_text("\n".join(firsts))
        print(f"{name:8} {FORMAT:7} {ROWS:5} rows a block, {CODEC:4}: {path.stat().st_size / 1e6:8,.0f} MB, {len(firsts):7,} blocks, {time.time() - began:4.0f} s", flush=True)


main()

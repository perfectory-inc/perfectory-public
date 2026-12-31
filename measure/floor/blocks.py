"""The large tables of the nation's copy as Arrow files of sorted blocks, with the first key of each block beside them.
usage: blocks.py <nation directory> <out directory> <rows a block> <none|lz4|zstd> [table ...]"""
import pathlib
import sys
import time

import duckdb
import pyarrow as pa

NATION, OUT, ROWS, CODEC = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), int(sys.argv[3]), sys.argv[4]


def raw(column):
    return f"unhex(replace({column}, '-', '')) AS {column}"


TABLES = {
    "place": (f"SELECT {raw('place_id')}, unit, scope, status, current_code, {raw('redirect_to')}, {raw('now_at')} FROM place_current", ["place_id"]),
    "version": (f"SELECT {raw('place_id')}, version_seq, status, current_code, {raw('redirect_to')}, release_id, published_at, removed FROM place_versions", ["place_id"]),
    "number": (f"SELECT pnu, {raw('place_id')} FROM place_of_code", ["pnu"]),
    "point": (f"SELECT pnu, {raw('place_id')}, lat, lon FROM parcel_codes", ["pnu"]),
    "road": (f"SELECT road_name, sigungu, main_no, sub_no, underground, pnu, {raw('place_id')} FROM road_addresses", ["road_name", "sigungu"]),
}


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    engine = duckdb.connect(str(NATION / "parcels.duckdb"), read_only=True)
    options = pa.ipc.IpcWriteOptions(compression=None if CODEC == "none" else CODEC)
    for name in sys.argv[5:] or TABLES:
        select, key = TABLES[name]
        began = time.time()
        rows = engine.sql(select).to_arrow_reader(ROWS * 64)
        ids = {field.name for field in rows.schema if pa.types.is_binary(field.type)}
        schema = pa.schema([pa.field(field.name, pa.binary(16) if field.name in ids else field.type) for field in rows.schema])
        firsts, held = [], None
        with (OUT / f"{name}.arrow").open("wb") as file, pa.ipc.new_file(file, schema, options=options) as writer:
            for batch in rows:
                batch = pa.record_batch([column.cast(field.type) if field.name in ids else column for column, field in zip(batch.columns, schema, strict=True)], schema=schema)
                # Blocks of one size, whatever the engine hands over at a time.
                held = batch if held is None else pa.concat_batches([held, batch])
                whole = held.num_rows // ROWS * ROWS
                for at in range(0, whole, ROWS):
                    firsts.append("\t".join(value.hex() if isinstance(value := held.column(name_)[at].as_py(), bytes) else str(value) for name_ in key))
                    writer.write_batch(held.slice(at, ROWS))
                held = held.slice(whole) if whole < held.num_rows else None
            if held is not None:
                firsts.append("\t".join(value.hex() if isinstance(value := held.column(name_)[0].as_py(), bytes) else str(value) for name_ in key))
                writer.write_batch(held)
        (OUT / f"{name}.keys").write_text("\n".join(firsts))
        print(f"{name:8} {ROWS:5} rows a block, {CODEC:4}: {(OUT / f'{name}.arrow').stat().st_size / 1e6:8,.0f} MB, {len(firsts):7,} blocks, {time.time() - began:4.0f} s", flush=True)


main()

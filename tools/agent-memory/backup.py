"""Hindsight's daily backup: one pg_dump (custom format, compressed) of its database into the host's
HINDSIGHT_BACKUP_DIR (.env) as <UTC time>.dump, and dumps older than 35 days, the one backup retention, removed.
Hindsight is derived (each Claude Code's memory files are the record), so a copy on the same host is enough.
Restore the newest:

    docker compose --env-file .env -f compose.yml exec -T db pg_restore -U hindsight -d hindsight --clean < <dir>/<newest>.dump
"""
import datetime
import os
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
KEEP = datetime.timedelta(days=35)


def settings(path):
    values = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        key, sep, value = line.partition("=")
        if sep and not key.lstrip().startswith("#"):
            values[key.strip()] = value.strip().strip('"')
    return values


def prune(directory, now):
    """Removes the dumps older than KEEP and returns their names."""
    removed = []
    for dump in sorted(directory.glob("*.dump")):
        age = now - datetime.datetime.fromtimestamp(dump.stat().st_mtime, datetime.timezone.utc)
        if age > KEEP:
            dump.unlink()
            removed.append(dump.name)
    return removed


def main():
    os.umask(0o077)  # a dump holds every memory
    directory = settings(HERE / ".env").get("HINDSIGHT_BACKUP_DIR")
    if not directory:
        sys.exit("hindsight backup: the host .env lacks HINDSIGHT_BACKUP_DIR")
    directory = pathlib.Path(directory)
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    now = datetime.datetime.now(datetime.timezone.utc)
    dump = directory / (now.strftime("%Y%m%dT%H%M%SZ") + ".dump")
    part = dump.with_suffix(".part")
    with part.open("wb") as out:
        subprocess.run(["docker", "compose", "--env-file", str(HERE / ".env"), "-f", str(HERE / "compose.yml"),
                        "exec", "-T", "db", "pg_dump", "-U", "hindsight", "-Fc", "hindsight"],
                       stdout=out, check=True)
    if part.stat().st_size == 0:
        part.unlink()
        sys.exit("hindsight backup: pg_dump wrote nothing")
    part.replace(dump)
    removed = prune(directory, now)
    print(f"hindsight backup: {dump} ({dump.stat().st_size:,} bytes), removed {len(removed)} past 35 days")


if __name__ == "__main__":
    main()

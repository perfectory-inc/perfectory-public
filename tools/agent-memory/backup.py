"""Hindsight's daily backup: one pg_dump (custom format, compressed) of its database, put in the R2 backup
bucket under hindsight/<UTC time>.dump; the bucket's lifecycle deletes each after 35 days, the one backup
retention. The newest dump also stays beside this script (latest.dump) for a quick local restore:

    docker compose --env-file .env -f compose.yml exec -T db pg_restore -U hindsight -d hindsight --clean < latest.dump

Its settings are the host .env's HINDSIGHT_BACKUP_* names (.env.example); no value is printed."""
import datetime
import os
import pathlib
import subprocess
import sys

import boto3

HERE = pathlib.Path(__file__).resolve().parent
NAMES = ("HINDSIGHT_BACKUP_R2_ENDPOINT", "HINDSIGHT_BACKUP_R2_BUCKET",
         "HINDSIGHT_BACKUP_R2_ACCESS_KEY_ID", "HINDSIGHT_BACKUP_R2_SECRET_ACCESS_KEY")


def settings(path):
    values = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        key, sep, value = line.partition("=")
        if sep and not key.lstrip().startswith("#"):
            values[key.strip()] = value.strip().strip('"')
    return values


def main():
    os.umask(0o077)  # the dump holds every memory
    env = settings(HERE / ".env")
    missing = [name for name in NAMES if not env.get(name)]
    if missing:
        sys.exit(f"hindsight backup: the host .env lacks {', '.join(missing)}")
    dump = HERE / "latest.dump.part"
    with dump.open("wb") as out:
        subprocess.run(["docker", "compose", "--env-file", str(HERE / ".env"), "-f", str(HERE / "compose.yml"),
                        "exec", "-T", "db", "pg_dump", "-U", "hindsight", "-Fc", "hindsight"],
                       stdout=out, check=True)
    if dump.stat().st_size == 0:
        sys.exit("hindsight backup: pg_dump wrote nothing")
    dump.replace(HERE / "latest.dump")
    key = "hindsight/" + datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ") + ".dump"
    r2 = boto3.client("s3", endpoint_url=env["HINDSIGHT_BACKUP_R2_ENDPOINT"], region_name="auto",
                      aws_access_key_id=env["HINDSIGHT_BACKUP_R2_ACCESS_KEY_ID"],
                      aws_secret_access_key=env["HINDSIGHT_BACKUP_R2_SECRET_ACCESS_KEY"])
    r2.upload_file(str(HERE / "latest.dump"), env["HINDSIGHT_BACKUP_R2_BUCKET"], key)
    print(f"hindsight backup: {key} ({(HERE / 'latest.dump').stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()

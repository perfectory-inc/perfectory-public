"""The task that brings the files V-World gives only through the RAON K agent (orchestration/foundation_dagster/task_lane.py
`bring`): each goes whole to the work store, one object a release, and the lane's own `collect-files` lands it from there.

`raon_batch <work prefix> <login slot> <release>,...`, under the run's Dagster Pipes session. It holds no key of the lakehouse and no
address of a database: its role reads the V-World login and writes the prefix, and its one message says of each release that did not
come why (`missed`)."""

from __future__ import annotations

import base64
import json
import os
import sys
import tempfile
import time
import zipfile
from pathlib import Path
from typing import Any

import boto3
import requests
from dagster_pipes import open_dagster_pipes

from foundation_provider_acquisition.raon import (
    DEFAULT_BROWSER_USER_AGENT,
    RaonRefused,
    RaonReplayRequest,
    acquire_raon_replay,
    fetch_vworld_cookie_header,
)

# Where the agent's container says that it listens (the contract's files.task.agent.ready_file), and how long that may take.
AGENT_READY_FILE = Path("/run/raon-agent/agent.out")
AGENT_BOOT_SECONDS = 60
# The provider closes long bodies early, and gives the rest by range: so many requests one file may take, and so many in a row
# that add nothing to it.
REQUESTS = 32
FRUITLESS = 4
# How many bytes at hand a resumed request asks for again. The range must repeat them, or it is of another body: without this two
# files were put together into archives that did not read (2026-11-29, 2026-12-02).
OVERLAP = 64 * 1024


def wait_for_the_agent() -> None:
    for _ in range(AGENT_BOOT_SECONDS * 5):
        if AGENT_READY_FILE.is_file() and "Opened http port" in AGENT_READY_FILE.read_text(errors="replace"):
            return
        time.sleep(0.2)
    raise SystemExit(f"the RAON agent did not open its port ({AGENT_READY_FILE})")


def login(slot: str, region: str) -> str:
    """The cookies of a V-World session: the slot holds base64 of a JSON object, as collect_lane.source_keys reads it."""
    held = boto3.client("secretsmanager", region_name=region).get_secret_value(SecretId=slot)["SecretString"]
    return fetch_vworld_cookie_header(**json.loads(base64.b64decode(held)), user_agent=DEFAULT_BROWSER_USER_AGENT)


def download(replay: RaonReplayRequest, path: Path) -> str:
    """The whole body of `replay` into `path`, asked again from where the provider broke off; its content type."""
    headers = {
        "content-type": replay.request_content_type,
        "cookie": replay.cookie_header,
        "referer": replay.referer_url,
        "user-agent": replay.user_agent,
    }
    headers = {name: value for name, value in headers.items() if value}
    ranges, fruitless = False, 0
    for _ in range(REQUESTS):
        held = path.stat().st_size if ranges else 0
        start = max(held - OVERLAP, 0)
        resumed = False
        try:
            with requests.request(
                replay.method,
                replay.replay_url,
                headers=headers | ({"range": f"bytes={start}-"} if held else {}),
                data=replay.post_data or None,
                stream=True,
                timeout=60,
            ) as answer:
                if not answer.ok:
                    raise RaonRefused(f"the provider answered HTTP {answer.status_code}")
                resumed = answer.status_code == 206 and answer.headers.get("content-range", "").startswith(f"bytes {start}-")
                ranges = resumed or answer.headers.get("accept-ranges", "").lower() == "bytes"
                with path.open("r+b" if resumed else "wb") as file:
                    file.seek(start if resumed else 0)
                    repeats = held - start if resumed else 0
                    for chunk in answer.iter_content(1024 * 1024):
                        again, chunk = chunk[:repeats], chunk[repeats:]
                        if again and file.read(len(again)) != again:
                            ranges = resumed = False
                            raise requests.RequestException("the range is of another body")
                        repeats -= len(again)
                        file.write(chunk)
                return answer.headers.get("content-type") or "application/octet-stream"
        except requests.RequestException as error:
            size = path.stat().st_size if path.exists() else 0
            print(f"the body broke off at {size} bytes ({type(error).__name__}); asking again", flush=True)
            if not resumed or size <= held:
                fruitless += 1
                if fruitless == FRUITLESS:
                    break
                time.sleep(2**fruitless)
            else:
                fruitless = 0
    raise RaonRefused("the provider's body broke off every time")


def check(path: Path, declared: int) -> None:
    """Refuses what is no whole archive: the provider answers a request it does not take with a page, and has put its pages into
    archives."""
    size = path.stat().st_size
    if size * 2 < declared:
        raise RaonRefused(f"{size} bytes came of the {declared} the page declares")
    try:
        with zipfile.ZipFile(path) as archive:
            for entry in archive.infolist():
                with archive.open(entry) as body:
                    if body.read(512).lstrip().lower().startswith((b"<html", b"<!doctype")):
                        raise RaonRefused(f"{entry.filename} in the archive is a page of the provider")
    except zipfile.BadZipFile as error:
        raise RaonRefused(f"no archive that reads came: {error}") from error


def bring(release: str, cookies: str, store: Any, bucket: str, key: str) -> None:
    download_ds_id, file_no = release.split("-")[:2]
    replay = acquire_raon_replay(
        download_ds_id=download_ds_id, file_no=file_no, cookie_header=cookies, user_agent=DEFAULT_BROWSER_USER_AGENT
    )
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "file"
        content_type = download(replay, path)
        check(path, replay.provider_declared_size_bytes)
        store.upload_file(str(path), bucket, key, ExtraArgs={"ContentType": content_type})
        print(f"{release}: {path.stat().st_size} bytes", flush=True)


def why(error: Exception) -> str:
    """What a run may say of `error`: the words of `requests` hold the address asked, whose query is the session's."""
    return type(error).__name__ if isinstance(error, requests.RequestException) else str(error)


def main(prefix: str, slot: str, releases: str) -> None:
    bucket, region = os.environ["FOUNDATION_PLATFORM_WORK_BUCKET"], os.environ["FOUNDATION_PLATFORM_WORK_REGION"]
    with open_dagster_pipes() as pipes:
        wait_for_the_agent()
        cookies, store = login(slot, region), boto3.client("s3", region_name=region)
        missed = {}
        for release in releases.split(","):
            try:
                bring(release, cookies, store, bucket, prefix + release)
            except Exception as error:
                missed[release] = why(error)
        pipes.report_custom_message({"missed": missed})


if __name__ == "__main__":
    main(*sys.argv[1:])

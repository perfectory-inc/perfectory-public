import base64
import json
import random
import threading
import zipfile
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
from pathlib import Path
from types import SimpleNamespace

import pytest
import requests

from foundation_provider_acquisition import raon_batch
from foundation_provider_acquisition.raon import RaonRefused, RaonReplayRequest

MIB = 1024 * 1024
BODY = random.Random(1).randbytes(3 * MIB + 7)


def whole(body: bytes, until: int | None = None):
    """An answer that promises the whole `body` and breaks off at `until`."""
    return lambda asked: (200, {"accept-ranges": "bytes"}, body[:until], len(body))


def rest(body: bytes, until: int | None = None):
    """An answer of the range asked for, broken off at `until`."""

    def answer(asked: str) -> tuple[int, dict[str, str], bytes, int]:
        start = int(asked.removeprefix("bytes=").removesuffix("-"))
        return 206, {"content-range": f"bytes {start}-{len(body) - 1}/{len(body)}"}, body[start:until], len(body) - start

    return answer


@contextmanager
def provider(*answers):
    """A provider on localhost that gives `answers` in turn; the address to ask, and the ranges it was asked for."""
    left, asked = list(answers), []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            asked.append(self.headers.get("range"))
            status, headers, body, promised = left.pop(0)(asked[-1])
            self.send_response(status)
            for name, value in {**headers, "content-type": "application/zip", "content-length": str(promised)}.items():
                self.send_header(name, value)
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *said: object) -> None:
            return None

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{server.server_port}/file", asked
    finally:
        server.shutdown()
        server.server_close()


def replay(url: str, declared: int = 42) -> RaonReplayRequest:
    return RaonReplayRequest(
        replay_url=url,
        request_content_type="",
        post_data="",
        provider_declared_size_bytes=declared,
        cookie_header="JSESSIONID=synthetic",
        user_agent="test-agent",
        referer_url="https://www.vworld.kr/",
        method="GET",
    )


@pytest.fixture(autouse=True)
def no_waiting(monkeypatch) -> None:
    monkeypatch.setattr(raon_batch.time, "sleep", lambda seconds: None)


def test_a_body_that_breaks_off_goes_on_from_there_and_the_range_repeats_what_is_held(tmp_path: Path) -> None:
    cut = 2 * MIB + 5
    with provider(whole(BODY, cut), rest(BODY, cut + MIB - 9), rest(BODY)) as (url, asked):
        assert raon_batch.download(replay(url), tmp_path / "file") == "application/zip"
    assert (tmp_path / "file").read_bytes() == BODY
    assert asked[:2] == [None, f"bytes={2 * MIB - raon_batch.OVERLAP}-"]


def test_a_range_of_another_body_is_not_put_to_the_one_held(tmp_path: Path) -> None:
    other = random.Random(2).randbytes(len(BODY))
    with provider(whole(BODY, 2 * MIB + 5), rest(other), whole(other)) as (url, asked):
        raon_batch.download(replay(url), tmp_path / "file")
    assert (tmp_path / "file").read_bytes() == other
    assert asked[2] is None


def test_a_body_that_never_grows_is_given_up(tmp_path: Path) -> None:
    with provider(*[whole(BODY, 9)] * raon_batch.FRUITLESS) as (url, asked):
        with pytest.raises(RaonRefused, match="broke off every time"):
            raon_batch.download(replay(url), tmp_path / "file")
    assert len(asked) == raon_batch.FRUITLESS


def test_an_answer_that_is_an_error_is_said(tmp_path: Path) -> None:
    with provider(lambda asked: (403, {}, b"no", 2)) as (url, _):
        with pytest.raises(RaonRefused, match="the provider answered HTTP 403"):
            raon_batch.download(replay(url), tmp_path / "file")


def archive(**entries: bytes) -> bytes:
    held = BytesIO()
    with zipfile.ZipFile(held, "w") as file:
        for name, body in entries.items():
            file.writestr(name, body)
    return held.getvalue()


@pytest.mark.parametrize(
    ("body", "declared", "why"),
    [
        (archive(a=b"shape"), 1_000_000, "bytes came of the 1000000 the page declares"),
        (archive(a=b"shape", b=b"  <!DOCTYPE html><p>no such file"), 42, "b in the archive is a page of the provider"),
        (b"<html>sign in again</html>", 42, "no archive that reads came"),
    ],
)
def test_what_is_no_whole_archive_is_refused(tmp_path: Path, body: bytes, declared: int, why: str) -> None:
    (tmp_path / "file").write_bytes(body)
    with pytest.raises(RaonRefused, match=why):
        raon_batch.check(tmp_path / "file", declared)


def test_a_run_brings_each_file_whole_and_says_why_another_did_not_come(monkeypatch, tmp_path: Path) -> None:
    held, told, body = {}, [], archive(shape=b"synthetic")
    login = base64.b64encode(json.dumps({"username": "alice", "password": "secret"}).encode()).decode()

    def client(service: str, region_name: str) -> SimpleNamespace:
        assert region_name == "ap-northeast-2"
        return SimpleNamespace(
            get_secret_value=lambda SecretId: {"SecretString": {"a/slot": login}[SecretId]},
            upload_file=lambda path, bucket, key, ExtraArgs: held.update({(bucket, key): (Path(path).read_bytes(), ExtraArgs)}),
        )

    def acquire(download_ds_id: str, file_no: str, cookie_header: str, user_agent: str) -> RaonReplayRequest:
        assert (download_ds_id, cookie_header) == ("20991231DS99991", "JSESSIONID=alice")
        if file_no == "2":
            raise RaonRefused("the page asked for the RAON agent, and none answered")
        if file_no == "3":
            raise requests.ConnectionError("https://dw.vworld.kr/raonkhandler.jsp?k00=synthetic-session")
        return replay(url)

    @contextmanager
    def pipes():
        yield SimpleNamespace(report_custom_message=told.append)

    ready = tmp_path / "agent.out"
    ready.write_text("[AGENT] Opened http port. : 8090\n", encoding="utf-8")
    monkeypatch.setattr(raon_batch, "AGENT_READY_FILE", ready)
    monkeypatch.setattr(raon_batch.boto3, "client", client)
    monkeypatch.setattr(raon_batch, "fetch_vworld_cookie_header", lambda username, password, user_agent: f"JSESSIONID={username}")
    monkeypatch.setattr(raon_batch, "acquire_raon_replay", acquire)
    monkeypatch.setattr(raon_batch, "open_dagster_pipes", pipes)
    monkeypatch.setenv("FOUNDATION_PLATFORM_WORK_BUCKET", "work-bucket")
    monkeypatch.setenv("FOUNDATION_PLATFORM_WORK_REGION", "ap-northeast-2")
    with provider(whole(body)) as (url, _):
        raon_batch.main("work/agent_files/", "a/slot", "20991231DS99991-1-x,20991231DS99991-2-x,20991231DS99991-3-x")
    assert held == {("work-bucket", "work/agent_files/20991231DS99991-1-x"): (body, {"ContentType": "application/zip"})}
    # The words of a failed request hold the address asked, whose query is the session's: its kind alone is said.
    assert told == [
        {
            "missed": {
                "20991231DS99991-2-x": "the page asked for the RAON agent, and none answered",
                "20991231DS99991-3-x": "ConnectionError",
            }
        }
    ]


def test_an_agent_that_never_listens_ends_the_run(monkeypatch, tmp_path: Path) -> None:
    monkeypatch.setattr(raon_batch, "AGENT_READY_FILE", tmp_path / "agent.out")
    with pytest.raises(SystemExit, match="did not open its port"):
        raon_batch.wait_for_the_agent()

import sys
from types import SimpleNamespace

import pytest

from foundation_provider_acquisition.raon import (
    RaonRefused,
    RaonReplayPostCandidate,
    RaonReplayRequest,
    RaonUploadedFile,
    acquire_raon_replay,
    extract_uploaded_files_from_script,
    fetch_vworld_cookie_header,
    raon_page_url,
    _choose_replay_post_candidate,
    _cookie_header_with_value,
    _cookies_from_cookie_header,
    _invoke_provider_filedown,
    _response_text,
    _zip_candidate_from_browser_response,
)


def test_raon_page_url_builds_provider_entry_url() -> None:
    assert (
        raon_page_url("20991231DS99991", "9001")
        == "https://www.vworld.kr/dtmk/downloadDtnaResourceFile.do?ds_file_sq=20991231DS999919001"
    )


def test_cookies_from_cookie_header_builds_browser_cookie_objects() -> None:
    cookies = _cookies_from_cookie_header("PJSESSIONID=pj; JSESSIONID=js")

    assert cookies == [
        {
            "name": "PJSESSIONID",
            "value": "pj",
            "domain": ".vworld.kr",
            "path": "/",
            "secure": True,
            "httpOnly": False,
        },
        {
            "name": "JSESSIONID",
            "value": "js",
            "domain": ".vworld.kr",
            "path": "/",
            "secure": True,
            "httpOnly": False,
        },
    ]


def test_cookie_header_with_value_replaces_or_appends_cookie() -> None:
    assert (
        _cookie_header_with_value("PJSESSIONID=pj; JSESSIONID=old", "JSESSIONID", "new")
        == "PJSESSIONID=pj; JSESSIONID=new"
    )
    assert (
        _cookie_header_with_value("PJSESSIONID=pj", "JSESSIONID", "new")
        == "PJSESSIONID=pj; JSESSIONID=new"
    )


def test_fetch_vworld_cookie_header_uses_encoded_login_form(monkeypatch) -> None:
    captured_request: dict[str, object] = {}

    class FakeResponse:
        cookies = [
            SimpleNamespace(name="JSESSIONID", value="session-value"),
            SimpleNamespace(name="VWORLD", value="vworld-value"),
        ]

        def raise_for_status(self) -> None:
            return None

        def json(self) -> dict[str, object]:
            return {"resultMap": {"result": "expirePw"}}

    def fake_post(url: str, **kwargs: object) -> FakeResponse:
        captured_request["url"] = url
        captured_request.update(kwargs)
        return FakeResponse()

    monkeypatch.setitem(sys.modules, "requests", SimpleNamespace(post=fake_post))

    cookie_header = fetch_vworld_cookie_header(
        username="alice",
        password="secret",
        user_agent="test-agent",
        base_uri="https://example.vworld.test",
    )

    assert cookie_header == "JSESSIONID=session-value; VWORLD=vworld-value"
    assert captured_request["url"] == "https://example.vworld.test/v4po_usrlogin_a004.do"
    assert captured_request["headers"] == {
        "user-agent": "test-agent",
        "x-requested-with": "XMLHttpRequest",
        "origin": "https://example.vworld.test",
        "referer": "https://example.vworld.test/anyId/login.do",
    }
    assert captured_request["data"] == {
        "usrIdeE": "YWxpY2U=",
        "usrPwdE": "c2VjcmV0",
        "nextUrl": "/v4po_main.do",
    }


def test_fetch_vworld_cookie_header_rejects_missing_credentials() -> None:
    with pytest.raises(ValueError, match="username and password"):
        fetch_vworld_cookie_header(username="", password="", user_agent="test-agent")


def test_extract_uploaded_files_from_script_parses_raon_file_identity() -> None:
    files = extract_uploaded_files_from_script(
        """
        function fileDown() {
          RAONKUPLOAD.AddUploadedFile(
            '1',
            'SYNTHETIC_SINGLE_20991231.zip',
            '/filestore/down_store/dtna/209912/synthetic-fixture.zip',
            '4096',
            '20991231DS99991|9001',
            G_UploadID
          );
        }
        """
    )

    assert files == [
        RaonUploadedFile(
            order="1",
            original_name="SYNTHETIC_SINGLE_20991231.zip",
            storage_path="/filestore/down_store/dtna/209912/synthetic-fixture.zip",
            size_bytes=4096,
            provider_identity="20991231DS99991|9001",
        )
    ]


def test_choose_replay_post_candidate_prefers_real_zip_document_post() -> None:
    candidates = [
        RaonReplayPostCandidate(
            url="https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00=first",
            post_data="k00=first",
            content_type="application/zip;charset=utf-8",
            request_content_type="application/x-www-form-urlencoded",
            content_disposition='attachment; filename="SYNTHETIC_SINGLE_20991231.zip";',
            content_length="0",
            status=200,
            resource_type="document",
        ),
        RaonReplayPostCandidate(
            url="https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00=real",
            post_data="k00=real",
            content_type="application/zip;charset=utf-8",
            request_content_type="application/x-www-form-urlencoded",
            content_disposition='attachment; filename="download.zip";',
            content_length=None,
            status=200,
            resource_type="document",
        ),
    ]

    chosen = _choose_replay_post_candidate(candidates)

    assert chosen is not None
    assert chosen.post_data == "k00=real"


def test_choose_replay_post_candidate_ignores_payloadless_zip_candidates() -> None:
    candidates = [
        RaonReplayPostCandidate(
            url="https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp",
            post_data="",
            content_type="application/zip;charset=utf-8",
            request_content_type="application/x-www-form-urlencoded",
            content_disposition='attachment; filename="download.zip";',
            content_length=None,
            status=200,
            resource_type="document",
        )
    ]

    assert _choose_replay_post_candidate(candidates) is None


def test_choose_replay_candidate_accepts_provider_filedown_get() -> None:
    candidates = [
        RaonReplayPostCandidate(
            url="https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00=long-provider-token",
            post_data="",
            content_type="application/zip;charset=utf-8",
            request_content_type=None,
            content_disposition='attachment; filename="download.zip";',
            content_length="4096",
            status=200,
            resource_type="document",
            method="GET",
        )
    ]

    chosen = _choose_replay_post_candidate(candidates)

    assert chosen is not None
    assert chosen.method == "GET"
    assert "k00=" in chosen.url


def test_choose_replay_candidate_prefers_provider_filedown_get_over_synthetic_post() -> None:
    candidates = [
        RaonReplayPostCandidate(
            url="https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00=provider-filedown",
            post_data="",
            content_type="application/zip;charset=utf-8",
            request_content_type=None,
            content_disposition='attachment; filename="download.zip";',
            content_length="4096",
            status=200,
            resource_type="document",
            method="GET",
        ),
        RaonReplayPostCandidate(
            url="https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp",
            post_data="k00=probe-post",
            content_type="application/zip;charset=utf-8",
            request_content_type="application/x-www-form-urlencoded",
            content_disposition='attachment; filename="download.zip";',
            content_length=None,
            status=200,
            resource_type="document",
            method="POST",
        ),
    ]

    chosen = _choose_replay_post_candidate(candidates)

    assert chosen is not None
    assert chosen.method == "GET"
    assert chosen.url.endswith("k00=provider-filedown")


def test_zip_candidate_from_browser_response_accepts_provider_filedown_get() -> None:
    response = SimpleNamespace(
        headers={
            "content-type": "application/zip;charset=utf-8",
            "content-disposition": 'attachment; filename="download.zip";',
            "content-length": "4096",
        },
        request=SimpleNamespace(
            method="GET",
            post_data=None,
            resource_type="document",
            headers={},
        ),
        url="https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00=long-provider-token",
        status=200,
    )

    candidate = _zip_candidate_from_browser_response(response)

    assert candidate is not None
    assert candidate.method == "GET"
    assert candidate.post_data == ""
    assert candidate.content_length == "4096"


def test_zip_candidate_from_browser_response_accepts_long_k00_get_before_zip_headers() -> None:
    long_k00 = "x" * 160
    response = SimpleNamespace(
        headers={
            "content-type": "text/plain;charset=utf-8",
            "content-length": "0",
        },
        request=SimpleNamespace(
            method="GET",
            post_data=None,
            resource_type="document",
            headers={},
        ),
        url=f"https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00={long_k00}",
        status=200,
    )

    candidate = _zip_candidate_from_browser_response(response)

    assert candidate is not None
    assert candidate.method == "GET"
    assert candidate.post_data == ""
    assert candidate.url.endswith(long_k00)


def test_invoke_provider_filedown_uses_original_provider_page_function() -> None:
    captured: dict[str, object] = {}

    class FakePage:
        def wait_for_function(self, script: str, *, timeout: int) -> None:
            captured["wait_script"] = script
            captured["wait_timeout"] = timeout

        def evaluate(self, script: str) -> dict[str, object]:
            captured["script"] = script
            return {"ok": True, "invocation": "provider_fileDown"}

    result = _invoke_provider_filedown(FakePage())

    assert result == {"ok": True, "invocation": "provider_fileDown"}
    assert "fileDown" in captured["wait_script"]
    assert captured["wait_timeout"] == 15_000
    assert "fileDown" in captured["script"]


def test_response_text_prefers_non_empty_html_body_over_empty_text() -> None:
    response = SimpleNamespace(text="", body=b"<html>RAONKUPLOAD.AddUploadedFile()</html>")

    assert _response_text(response) == "<html>RAONKUPLOAD.AddUploadedFile()</html>"


PAGE_URL = "https://www.vworld.kr/dtmk/downloadDtnaResourceFile.do?ds_file_sq=20991231DS999919001"
HANDLER = "https://dw.vworld.kr/vwDnMng/raonkupload/handler/raonkhandler.jsp"
PAGE = "RAONKUPLOAD.AddUploadedFile('1', 'download.zip', '/filestore/synthetic.zip', '42', '20991231DS99991|9001');"


def answer(url: str, method: str = "POST", **headers: str) -> SimpleNamespace:
    """What a page of the provider was answered, as Playwright's response says it."""
    return SimpleNamespace(
        url=url,
        status=200,
        headers={name.replace("_", "-"): value for name, value in headers.items()},
        request=SimpleNamespace(method=method, post_data=None, resource_type="document", headers={}),
    )


THE_FILE = answer(f"{HANDLER}?k00={'x' * 160}", "GET", content_type="application/zip;charset=utf-8", content_length="42")


def acquire(monkeypatch, *answers: SimpleNamespace, page: str = PAGE, error: str | None = None):
    """The replay of a page that holds `page`, whose fileDown fails with `error` or is answered `answers`; and how the browser
    was opened, each time."""
    opened = []

    class Page:
        def on(self, event: str, handler) -> None:
            self.handler = handler

        def wait_for_function(self, script: str, *, timeout: int) -> None:
            return None

        def evaluate(self, script: str) -> dict[str, object]:
            return {"ok": error is None, "error": error}

        def wait_for_event(self, event: str, *, predicate, timeout: int) -> None:
            for each in answers:
                self.handler(each)

    class Session:
        def __init__(self, **options: object) -> None:
            opened.append(options)

        def __enter__(self):
            return self

        def __exit__(self, *raised: object) -> None:
            return None

        def fetch(self, url: str, *, page_setup=None, page_action=None, **options: object) -> SimpleNamespace:
            assert url == PAGE_URL
            if page_action:
                tab = Page()
                page_setup(tab)
                page_action(tab)
            return SimpleNamespace(html_content=page)

    monkeypatch.setitem(sys.modules, "scrapling.fetchers", SimpleNamespace(DynamicSession=Session))
    replay = acquire_raon_replay(
        download_ds_id="20991231DS99991", file_no="9001", cookie_header="PJSESSIONID=pj", user_agent="test-agent"
    )
    return replay, opened


def test_the_request_is_the_one_the_page_made_and_the_session_goes_to_vworld_only(monkeypatch) -> None:
    replay, opened = acquire(monkeypatch, THE_FILE)
    assert replay == RaonReplayRequest(
        replay_url=THE_FILE.url,
        request_content_type="",
        post_data="",
        provider_declared_size_bytes=42,
        cookie_header="PJSESSIONID=pj",
        user_agent="test-agent",
        referer_url=PAGE_URL,
        method="GET",
    )
    for options in opened:
        # An extra header goes to every host the page asks, a cookie to its own.
        assert options["extra_headers"] == {"User-Agent": "test-agent"}
        assert [(cookie["name"], cookie["domain"], cookie["secure"]) for cookie in options["cookies"]] == [
            ("PJSESSIONID", ".vworld.kr", True)
        ]


def test_the_session_the_handler_gave_goes_with_the_request(monkeypatch) -> None:
    replay, _ = acquire(monkeypatch, answer(HANDLER, set_cookie="JSESSIONID=raon-session; Path=/; Secure"), THE_FILE)
    assert replay.cookie_header == "PJSESSIONID=pj; JSESSIONID=raon-session"


@pytest.mark.parametrize(
    ("answers", "said", "why"),
    [
        ([], {}, "provider fileDown did not produce a replayable zip request"),
        (
            [answer("https://www.vworld.kr/raonkupload/agent/raonkSetup.exe", "GET")],
            {},
            "the page asked for the RAON agent, and none answered",
        ),
        ([THE_FILE], {"error": "fileDown is gone"}, "fileDown is gone"),
        ([THE_FILE], {"page": "<html></html>"}, "RAON uploaded-file metadata was not found in provider page"),
    ],
)
def test_a_page_that_brings_no_file_says_why(monkeypatch, answers, said, why) -> None:
    with pytest.raises(RaonRefused, match=why):
        acquire(monkeypatch, *answers, **said)


def test_a_page_that_did_not_load_says_so(monkeypatch) -> None:
    def refuses(**options: object) -> None:
        raise RuntimeError("no browser in this test")

    monkeypatch.setitem(sys.modules, "scrapling.fetchers", SimpleNamespace(DynamicSession=refuses))
    with pytest.raises(RaonRefused, match="the provider page did not load: no browser in this test"):
        acquire_raon_replay(download_ds_id="20991231DS99991", file_no="9001")


@pytest.mark.parametrize(
    "url",
    [
        "https://collector.example.test/raonkhandler.jsp",
        "https://vworld.kr.example.test/raonkhandler.jsp",
        "http://dw.vworld.kr/raonkhandler.jsp",
        "https://127.0.0.1:8090/raonk",
    ],
)
def test_the_session_is_never_replayed_off_vworld(monkeypatch, url: str) -> None:
    with pytest.raises(ValueError, match="refusing to replay the VWorld session"):
        acquire(monkeypatch, answer(f"{url}?k00={'x' * 160}", "GET"))

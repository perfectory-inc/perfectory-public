"""The request V-World's page makes for one file's bytes. The provider gives a file over about 500 MB only through the RAON K
agent: a browser opens the file's page and calls its fileDown, the agent on localhost answers it, and the download the page
then asks for is taken here, to be asked for again by raon_batch.py."""

from __future__ import annotations

import base64
import re
from dataclasses import dataclass
from typing import Any
from urllib.parse import parse_qsl, urlsplit

DEFAULT_BROWSER_USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
    "AppleWebKit/537.36 (KHTML, like Gecko) "
    "Chrome/120.0.0.0 Safari/537.36"
)

# How long the page's fileDown may take to bring the ZIP answer (its headers; the body is replayed, not read here).
FILEDOWN_RESPONSE_TIMEOUT_MS = 60_000


class RaonRefused(RuntimeError):
    """Why a file did not come, in words that hold nothing of the V-World session."""


@dataclass(frozen=True)
class RaonUploadedFile:
    order: str
    original_name: str
    storage_path: str
    size_bytes: int
    provider_identity: str


@dataclass(frozen=True)
class RaonReplayPostCandidate:
    url: str
    post_data: str
    content_type: str | None
    request_content_type: str | None
    content_disposition: str | None
    content_length: str | None
    status: int | None
    resource_type: str
    method: str = "POST"


@dataclass(frozen=True)
class RaonReplayRequest:
    replay_url: str
    request_content_type: str
    post_data: str
    provider_declared_size_bytes: int
    cookie_header: str | None
    user_agent: str | None
    referer_url: str
    method: str = "POST"


def raon_page_url(download_ds_id: str, file_no: str) -> str:
    if not download_ds_id or not file_no:
        raise ValueError("download_ds_id and file_no are required")
    return (
        "https://www.vworld.kr/dtmk/downloadDtnaResourceFile.do"
        f"?ds_file_sq={download_ds_id}{file_no}"
    )


def _cookies_from_cookie_header(cookie_header: str | None) -> list[dict[str, object]]:
    if not cookie_header:
        return []
    cookies: list[dict[str, object]] = []
    for raw_part in cookie_header.split(";"):
        part = raw_part.strip()
        if not part or "=" not in part:
            continue
        name, value = part.split("=", 1)
        name = name.strip()
        value = value.strip()
        if not name:
            continue
        cookies.append(
            {
                "name": name,
                "value": value,
                "domain": ".vworld.kr",
                "path": "/",
                "secure": True,
                "httpOnly": False,
            }
        )
    return cookies


def _cookie_header_with_value(
    cookie_header: str | None,
    name: str,
    value: str,
) -> str:
    pairs: list[tuple[str, str]] = []
    replaced = False
    for raw_part in (cookie_header or "").split(";"):
        part = raw_part.strip()
        if not part or "=" not in part:
            continue
        part_name, part_value = part.split("=", 1)
        if part_name.strip() == name:
            pairs.append((name, value))
            replaced = True
        else:
            pairs.append((part_name.strip(), part_value.strip()))
    if not replaced:
        pairs.append((name, value))
    return "; ".join(f"{part_name}={part_value}" for part_name, part_value in pairs)


def _cookie_value_from_set_cookie(set_cookie_header: str, name: str) -> str | None:
    pattern = re.compile(rf"(?:^|,\s*){re.escape(name)}=([^;,]+)")
    match = pattern.search(set_cookie_header)
    return match.group(1) if match else None


def extract_uploaded_files_from_script(script_text: str) -> list[RaonUploadedFile]:
    files: list[RaonUploadedFile] = []
    for match in re.finditer(
        r"RAONKUPLOAD\.AddUploadedFile\s*\((?P<args>.*?)\)\s*;",
        script_text,
        flags=re.DOTALL,
    ):
        string_args = _extract_single_quoted_js_strings(match.group("args"))
        if len(string_args) < 5:
            continue
        size_text = string_args[3]
        if not size_text.isdigit():
            continue
        files.append(
            RaonUploadedFile(
                order=string_args[0],
                original_name=string_args[1],
                storage_path=string_args[2],
                size_bytes=int(size_text),
                provider_identity=string_args[4],
            )
        )
    return files


def _extract_single_quoted_js_strings(text: str) -> list[str]:
    values: list[str] = []
    for match in re.finditer(r"'((?:\\'|[^'])*)'", text):
        values.append(match.group(1).replace("\\'", "'"))
    return values


def _choose_replay_post_candidate(
    candidates: list[RaonReplayPostCandidate],
) -> RaonReplayPostCandidate | None:
    replayable = [
        candidate
        for candidate in candidates
        if candidate.post_data or candidate.method.upper() == "GET"
    ]
    if not replayable:
        return None

    provider_filedown_gets = [
        candidate
        for candidate in replayable
        if candidate.method.upper() == "GET"
        and "k00=" in candidate.url
        and candidate.content_length not in {"0", "0.0"}
    ]
    if provider_filedown_gets:
        return provider_filedown_gets[-1]

    non_empty_downloads = [
        candidate
        for candidate in replayable
        if candidate.content_length not in {"0", "0.0"}
    ]
    if non_empty_downloads:
        return non_empty_downloads[-1]
    return replayable[-1]


def _uploaded_file_for_identity(
    files: list[RaonUploadedFile],
    download_ds_id: str,
    file_no: str,
) -> RaonUploadedFile | None:
    expected_identity = f"{download_ds_id}|{file_no}"
    for file in files:
        if file.provider_identity == expected_identity:
            return file
    return files[0] if files else None


def build_replay_request(
    candidate: RaonReplayPostCandidate,
    uploaded_file: RaonUploadedFile,
    *,
    cookie_header: str | None,
    user_agent: str | None,
    referer_url: str,
) -> RaonReplayRequest:
    _require_vworld_url(candidate.url)
    return RaonReplayRequest(
        replay_url=candidate.url,
        request_content_type=(
            candidate.request_content_type or "application/x-www-form-urlencoded"
            if candidate.method.upper() == "POST"
            else ""
        ),
        post_data=candidate.post_data,
        provider_declared_size_bytes=uploaded_file.size_bytes,
        cookie_header=cookie_header,
        user_agent=user_agent,
        referer_url=referer_url,
        method=candidate.method.upper(),
    )


def _zip_candidate_from_browser_response(
    response: object,
) -> RaonReplayPostCandidate | None:
    headers = getattr(response, "headers", None)
    if not isinstance(headers, dict):
        return None

    content_type = _header_value(headers, "content-type")
    content_disposition = _header_value(headers, "content-disposition")

    request = getattr(response, "request", None)
    if request is None:
        return None

    method = getattr(request, "method", None)
    if method not in {"GET", "POST"}:
        return None

    post_data = getattr(request, "post_data", None)
    if not isinstance(post_data, str):
        post_data = ""

    url = getattr(response, "url", None)
    if not isinstance(url, str):
        return None

    looks_zip = _looks_like_zip_download(content_type, content_disposition)
    k00_token = _k00_token(url)
    long_k00_get = method == "GET" and k00_token is not None and len(k00_token) > 100
    if not looks_zip and not long_k00_get:
        return None
    if method == "GET" and k00_token is None:
        return None

    status = getattr(response, "status", None)
    if not isinstance(status, int):
        status = None

    resource_type = getattr(request, "resource_type", "")
    if not isinstance(resource_type, str):
        resource_type = ""
    request_headers = getattr(request, "headers", None)
    request_content_type = (
        _header_value(request_headers, "content-type")
        if isinstance(request_headers, dict)
        else None
    )

    return RaonReplayPostCandidate(
        url=url,
        post_data=post_data,
        content_type=content_type,
        request_content_type=request_content_type,
        content_disposition=content_disposition,
        content_length=_header_value(headers, "content-length"),
        status=status,
        resource_type=resource_type,
        method=method,
    )


def _looks_like_zip_download(
    content_type: str | None,
    content_disposition: str | None,
) -> bool:
    normalized_type = (content_type or "").lower()
    normalized_disposition = (content_disposition or "").lower()
    return "application/zip" in normalized_type or ".zip" in normalized_disposition


def _looks_like_agent_runtime_request(url: str, content_type: str | None) -> bool:
    normalized_url = url.lower()
    normalized_type = (content_type or "").lower()
    return (
        "raonkupload/agent/" in normalized_url
        or "raonksetup" in normalized_url
        or "installguide" in normalized_url
        or "application/x-msdownload" in normalized_type
    )


def _k00_token(url: str) -> str | None:
    for key, value in parse_qsl(urlsplit(url).query, keep_blank_values=True):
        if key == "k00":
            return value
    return None


def _header_value(headers: dict[object, object], name: str) -> str | None:
    expected = name.lower()
    for key, value in headers.items():
        if str(key).lower() == expected and value is not None:
            return str(value)
    return None


def _invoke_provider_filedown(page: Any) -> dict[str, Any]:
    wait_for_function = getattr(page, "wait_for_function", None)
    if callable(wait_for_function):
        wait_for_function(
            "() => typeof window.fileDown === 'function' || typeof fileDown === 'function'",
            timeout=15_000,
        )
    return page.evaluate(
        """
        () => {
          try {
            if (typeof window.fileDown === 'function') {
              window.fileDown();
              return { ok: true, invocation: 'provider_fileDown' };
            }
            if (typeof fileDown === 'function') {
              fileDown();
              return { ok: true, invocation: 'provider_fileDown' };
            }
            return { ok: false, error: 'provider fileDown function was not found' };
          } catch (error) {
            return {
              ok: false,
              error: String(error && (error.stack || error.message || error))
            };
          }
        }
        """
    )


def _string_or_none(value: object) -> str | None:
    return value if isinstance(value, str) else None


def _uploaded_files(page_url: str, *, cookie_header: str | None, user_agent: str | None) -> list[RaonUploadedFile]:
    from scrapling.fetchers import DynamicSession

    try:
        with DynamicSession(
            headless=True,
            disable_resources=False,
            network_idle=True,
            # The session cookie goes to VWorld only: an extra header is sent on every request the
            # browser context makes, to any host (scrapling 0.4.11 hands extra_headers to
            # new_context(extra_http_headers=...) and page.set_extra_http_headers).
            cookies=_cookies_from_cookie_header(cookie_header),
            extra_headers=_extra_headers(user_agent),
        ) as session:
            page = session.fetch(page_url, load_dom=True)
    except Exception as exc:  # pragma: no cover - live browser/provider dependent
        # The page that did not load says so: 111 failures of 2026-11-28..12-02 were its load timing out, reported as
        # missing metadata.
        raise RaonRefused(f"the provider page did not load: {exc}") from exc
    return extract_uploaded_files_from_script(_response_text(page))


def acquire_raon_replay(
    *,
    download_ds_id: str,
    file_no: str,
    cookie_header: str | None = None,
    user_agent: str | None = None,
) -> RaonReplayRequest:
    """The request for the bytes of the file `download_ds_id`-`file_no`; RaonRefused when the page makes none."""
    from scrapling.fetchers import DynamicSession

    page_url = raon_page_url(download_ds_id, file_no)
    uploaded_file = _uploaded_file_for_identity(
        _uploaded_files(page_url, cookie_header=cookie_header, user_agent=user_agent),
        download_ds_id,
        file_no,
    )
    if uploaded_file is None:
        raise RaonRefused("RAON uploaded-file metadata was not found in provider page")

    candidates: list[RaonReplayPostCandidate] = []
    capture: dict[str, Any] = {}

    def page_setup(page: object) -> None:
        def on_response(response: object) -> None:
            response_url = getattr(response, "url", None)
            headers = getattr(response, "headers", None)
            content_type = (
                _header_value(headers, "content-type")
                if isinstance(headers, dict)
                else None
            )
            if isinstance(response_url, str) and _looks_like_agent_runtime_request(
                response_url,
                content_type,
            ):
                capture["agent_runtime_required"] = True
            if isinstance(headers, dict):
                set_cookie = _header_value(headers, "set-cookie")
                if set_cookie:
                    jsessionid = _cookie_value_from_set_cookie(set_cookie, "JSESSIONID")
                    if jsessionid:
                        capture["replay_cookie_header"] = _cookie_header_with_value(
                            cookie_header,
                            "JSESSIONID",
                            jsessionid,
                        )
            candidate = _zip_candidate_from_browser_response(response)
            if candidate is not None:
                candidates.append(candidate)

        page.on("response", on_response)

    def page_action(page: object) -> None:
        try:
            called = _invoke_provider_filedown(page)
            if not called["ok"]:
                capture["error_message"] = called["error"]
            elif not candidates:
                # Wait for the ZIP answer itself, not a fixed time: one that came during fileDown is already a
                # candidate (Playwright dispatches events only inside its own calls).
                page.wait_for_event(
                    "response",
                    predicate=lambda response: _zip_candidate_from_browser_response(response)
                    is not None,
                    timeout=FILEDOWN_RESPONSE_TIMEOUT_MS,
                )
        except Exception as exc:  # pragma: no cover - live provider dependent
            capture["error_message"] = str(exc)

    try:
        with DynamicSession(
            headless=True,
            disable_resources=False,
            network_idle=True,
            # The cookie goes to VWorld only (see _uploaded_files).
            cookies=_cookies_from_cookie_header(cookie_header),
            extra_headers=_extra_headers(user_agent),
            timeout=60_000,
        ) as session:
            session.fetch(
                page_url,
                load_dom=True,
                wait=1_000,
                page_setup=page_setup,
                page_action=page_action,
            )
    except Exception as exc:  # pragma: no cover - live browser/provider dependent
        raise RaonRefused(str(exc)) from exc

    candidate = _choose_replay_post_candidate(candidates)
    if candidate is None:
        raise RaonRefused(
            _string_or_none(capture.get("error_message"))
            or (
                "the page asked for the RAON agent, and none answered"
                if capture.get("agent_runtime_required")
                else "provider fileDown did not produce a replayable zip request"
            )
        )
    return build_replay_request(
        candidate,
        uploaded_file,
        cookie_header=_string_or_none(capture.get("replay_cookie_header")) or cookie_header,
        user_agent=user_agent,
        referer_url=page_url,
    )


def _response_text(response: object) -> str:
    for attr in ("html_content", "body", "content", "text"):
        value = getattr(response, attr, None)
        if isinstance(value, str):
            if value:
                return value
            continue
        if isinstance(value, bytes):
            if value:
                return value.decode("utf-8", errors="replace")
            continue
        if attr in {"html_content", "text"} and value is not None:
            text = str(value)
            if text:
                return text
    return str(response)


def fetch_vworld_cookie_header(
    *,
    username: str,
    password: str,
    user_agent: str,
    base_uri: str = "https://www.vworld.kr",
) -> str:
    if not username or not password:
        raise ValueError("VWorld username and password are required for provider login")

    import requests

    login_url = f"{base_uri.rstrip('/')}/v4po_usrlogin_a004.do"
    referer_url = f"{base_uri.rstrip('/')}/anyId/login.do"
    response = requests.post(
        login_url,
        headers={
            "user-agent": user_agent,
            "x-requested-with": "XMLHttpRequest",
            "origin": base_uri.rstrip("/"),
            "referer": referer_url,
        },
        data={
            "usrIdeE": base64.b64encode(username.encode()).decode(),
            "usrPwdE": base64.b64encode(password.encode()).decode(),
            "nextUrl": "/v4po_main.do",
        },
        timeout=30,
    )
    response.raise_for_status()
    result = response.json()
    login_result = str(result.get("resultMap", {}).get("result", ""))
    if login_result not in {"success", "expirePw"}:
        raise RuntimeError("VWorld login did not return a session-bearing result")
    if not response.cookies:
        raise RuntimeError("VWorld login did not return session cookies")
    return "; ".join(f"{cookie.name}={cookie.value}" for cookie in response.cookies)


def _extra_headers(user_agent: str | None) -> dict[str, str] | None:
    # Never the cookie: these go to every host the page asks (see the sessions above).
    return {"User-Agent": user_agent} if user_agent else None


def _require_vworld_url(url: str) -> None:
    """Refuses to send the VWorld session anywhere but VWorld over https: the replay URL is whatever the RAON page asked
    for, and the session cookie goes with it."""
    parts = urlsplit(url)
    host = (parts.hostname or "").lower()
    if parts.scheme != "https" or not (host == "vworld.kr" or host.endswith(".vworld.kr")):
        raise ValueError(f"refusing to replay the VWorld session to {parts.scheme}://{host}")

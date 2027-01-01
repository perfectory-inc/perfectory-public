"""A call of Zitadel's API from a one-off task that runs its own Zitadel beside it."""

from __future__ import annotations

import json
import urllib.request
from collections.abc import Callable


def caller(url: str, issuer_host: str, token: str, urlopen: Callable = urllib.request.urlopen, timeout: int = 30) -> Callable[..., dict]:
    """`call(method, path, body)`, its answer. Zitadel finds its instance by the issuer's host, as Login V2 calls it in
    the service's task. A refusal is urllib's HTTPError."""
    headers = {"Authorization": f"Bearer {token}", "Host": issuer_host, "X-Forwarded-Proto": "https",
               "Content-Type": "application/json"}

    def call(method: str, path: str, body: dict | None = None) -> dict:
        request = urllib.request.Request(f"{url}{path}", method=method, headers=headers,
                                         data=None if body is None else json.dumps(body).encode())
        with urlopen(request, timeout=timeout) as response:
            return json.loads(response.read() or b"{}")

    return call

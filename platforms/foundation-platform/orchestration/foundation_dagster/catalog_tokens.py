"""The run's one Lakekeeper token of each catalog client (W136, 2026-12-17), handed to every publisher command the run
starts in the variable the publisher starts its token store from (lakehouse_rest_catalog.rs HANDED_TOKENS_ENV): a
command that starts with a fresh token asks Cognito for none, and neither does a DuckDB stage in it
(duckdb_parquet_stage.rs kept_token).

Cognito bills each client-credentials token (about 0.00225 USD). 2026-12-16: 1,789 tokens for 822 runs, 2 to 13 a run
(CloudTrail Token_POST by client: lineage_derive 67 for 5 runs, court_auction_silver 60 for 5), because each publisher
process a run started (its command, each contract check's lakehouse-query, a rebuild's publish) exchanged its own;
#2315 handed one down only inside run-by-pnu-bake. Every command a run starts takes its catalog client from
collect_lane.run_catalog_client, so the store here, one per process (a run's step, or a lane's task), is where the
run's token is exchanged: once, and again only when it has less than HANDED_TOKEN_MIN_SECONDS left. When the exchange
fails nothing is handed and each command exchanges its own, as before. Plain Python, no Dagster: a lane's task
(task_lane.py) runs it too.

A principal that is an AWS role has no client: STS gives the task's role a token (GetWebIdentityToken) and `window`
answers with it on 127.0.0.1, in the shape of the token endpoint every engine already asks again when its token ends.
DuckDB's iceberg extension has no other way to a new token in the middle of a step (2.0: a client or a refresh token).
"""

from __future__ import annotations

import base64
import binascii
import functools
import http.server
import json
import sys
import threading
import time
import urllib.parse
import urllib.request

# Seconds a run's token must still have for a command it starts to take it (a lane's token lives 60 minutes,
# lakekeeper-prod.contract.json lane_access_token_minutes): a command keeps a handed token until two minutes before it
# expires (lakehouse_rest_catalog.rs RENEW_BEFORE_EXPIRY_SECONDS) and then exchanges its own.
HANDED_TOKEN_MIN_SECONDS = 900
# How long a role's token lives: it may not outlive the keys it was asked with, and botocore renews a task role's keys
# once they have less than ten minutes left.
ROLE_TOKEN_SECONDS = 540


def role_token(sts, audience, seconds=ROLE_TOKEN_SECONDS):
    """A token of the task's own role for the catalog named `audience`, by `sts` (a boto3 client)."""
    return sts.get_web_identity_token(Audience=[audience], DurationSeconds=seconds, SigningAlgorithm="RS256")["WebIdentityToken"]


@functools.cache
def window(audience):
    """The address of this process's token endpoint: open on 127.0.0.1 alone while the process lives, for one audience.
    Asked, it answers with a new token of the task's role, or 503, on which the engine that asked fails."""
    import boto3
    sts = boto3.client("sts")

    class Window(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            self.rfile.read(int(self.headers.get("Content-Length", 0)))
            try:
                status, answer = 200, {"access_token": role_token(sts, audience), "token_type": "bearer",
                                       "expires_in": ROLE_TOKEN_SECONDS}
            except Exception as error:  # noqa: BLE001 - whatever AWS refused with, the engine is told, not left waiting
                code = getattr(error, "response", {}).get("Error", {}).get("Code", type(error).__name__)
                print(f"the role got no token for {audience}: {code}", file=sys.stderr, flush=True)
                status, answer = 503, {"error": "temporarily_unavailable"}
            body = json.dumps(answer).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            """No access log."""

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Window)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/token"


def token_expiry(token, otherwise):
    """The Unix second `token` (a JWT) expires at, its `exp` claim, or `otherwise` for a token that is no JWT."""
    try:
        payload = token.split(".")[1]
        return int(json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))["exp"])
    except (IndexError, ValueError, KeyError, TypeError, binascii.Error):
        return int(otherwise)


def exchange_token(token_uri, client_id, secret, scope, opener=urllib.request.urlopen):
    """(access token, exp) of one client-credentials exchange at the lane's token endpoint (Cognito)."""
    basic = base64.b64encode(f"{client_id}:{secret}".encode()).decode()
    request = urllib.request.Request(token_uri, method="POST", data=urllib.parse.urlencode(
        {"grant_type": "client_credentials", "scope": scope}).encode(), headers={
        "Authorization": f"Basic {basic}", "Content-Type": "application/x-www-form-urlencoded"})
    with opener(request, timeout=30) as answer:
        said = json.loads(answer.read())
    return said["access_token"], token_expiry(said["access_token"], time.time() + int(said["expires_in"]))


class RunTokens:
    """The process's token of each client, exchanged once and again only near its end (the module's note)."""

    def __init__(self, exchange=None, clock=None):
        self._held = {}
        self._exchange = exchange or exchange_token
        self._clock = clock or time.time

    def handed(self, token_uri, client_id, secret, scope):
        """The handed-tokens value (a JSON object of the client's key and its token, as the publisher reads it), or
        None for no client or an exchange that failed."""
        if not (token_uri and client_id and secret):
            return None
        # The publisher's key of a client's token (lakehouse_rest_catalog.rs client_key).
        key = f"{token_uri}\n{client_id}\n{scope}"
        held = self._held.get(key)
        if held is None or held[1] - self._clock() < HANDED_TOKEN_MIN_SECONDS:
            try:
                held = self._exchange(token_uri, client_id, secret, scope)
            except (OSError, ValueError, KeyError):
                return None
            self._held[key] = held
        return json.dumps({key: {"authorization": f"Bearer {held[0]}", "exp": held[1]}})

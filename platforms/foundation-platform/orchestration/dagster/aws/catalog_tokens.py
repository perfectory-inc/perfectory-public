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
"""

from __future__ import annotations

import base64
import binascii
import json
import time
import urllib.parse
import urllib.request

# Seconds a run's token must still have for a command it starts to take it (a lane's token lives 60 minutes,
# lakekeeper-prod.contract.json lane_access_token_minutes): a command keeps a handed token until two minutes before it
# expires (lakehouse_rest_catalog.rs RENEW_BEFORE_EXPIRY_SECONDS) and then exchanges its own.
HANDED_TOKEN_MIN_SECONDS = 900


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

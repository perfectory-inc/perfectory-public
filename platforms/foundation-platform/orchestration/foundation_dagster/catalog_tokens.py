"""The one way into the Lakekeeper catalog: the task's own role. STS gives the role a token (GetWebIdentityToken) and
`window` answers with it on 127.0.0.1, in the shape of the token endpoint every engine already asks again when its token
ends. DuckDB's iceberg extension has no other way to a new token in the middle of a step (2.0: a client or a refresh
token). Plain Python, no Dagster: a lane's task (task_lane.py) and the Spark task (deploy/maintenance) run it too.
"""

from __future__ import annotations

import datetime
import functools
import http.server
import json
import os
import subprocess
import sys
import threading

# How long a role's token lives: it may not outlive the keys it was asked with, and botocore renews a task role's keys
# once they have less than ten minutes left.
ROLE_TOKEN_SECONDS = 540


def role_token(sts, audience, seconds=ROLE_TOKEN_SECONDS):
    """(a token of the task's own role for the catalog named `audience`, when it ends), by `sts` (a boto3 client)."""
    answer = sts.get_web_identity_token(Audience=[audience], DurationSeconds=seconds, SigningAlgorithm="RS256")
    return answer["WebIdentityToken"], answer["Expiration"]


@functools.cache
def window(audience, seconds=ROLE_TOKEN_SECONDS):
    """The address of this process's token endpoint: open on 127.0.0.1 alone while the process lives, for one audience.
    Asked, it answers with a new token of the task's role, or 503, on which the engine that asked fails."""
    import boto3
    sts = boto3.client("sts")

    class Window(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            self.rfile.read(int(self.headers.get("Content-Length", 0)))
            try:
                token, ends = role_token(sts, audience, seconds)
                left = (ends - datetime.datetime.now(datetime.UTC)).total_seconds()
                status, answer = 200, {"access_token": token, "token_type": "bearer", "expires_in": int(left)}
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


if __name__ == "__main__":
    # catalog_tokens.py <audience> <variable> <command...>: a command that is a task of its own, with the window's address
    # in `variable`. A task lives less than the hour its first token does.
    audience, variable, *command = sys.argv[1:]
    sys.exit(subprocess.run(command, env={**os.environ, variable: window(audience, 3600)}, check=False).returncode)

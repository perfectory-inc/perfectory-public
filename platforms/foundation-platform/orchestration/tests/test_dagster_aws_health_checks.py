"""The containers' health checks that ask what Dagster's own commands ask (contract dagster.code_server_health_check,
infra/aws/daemon-check.py).

Dagster's `api grpc-health-check` and `liveness-check` each start a whole Dagster to ask one question, 1 to 2 CPU
seconds every check on services that were otherwise idle (2026-12-23). A `test_dagster_*` file, so that it runs
where Dagster is installed.
"""

import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import threading
import unittest
from concurrent import futures

try:
    import dagster
    import grpc
    from dagster._core.storage.runs.schema import DaemonHeartbeatsTable
    from dagster._daemon.controller import DEFAULT_DAEMON_HEARTBEAT_TOLERANCE_SECONDS
    from grpc_health.v1 import health, health_pb2, health_pb2_grpc
except ModuleNotFoundError as missing:
    if missing.name not in ("dagster", "grpc"):
        raise
    dagster = None

PLATFORM = pathlib.Path(__file__).parents[2]
STACK = PLATFORM / "infra" / "aws"
# The container's own patience (infra/aws/code-servers.tf healthCheck timeout): past it ECS kills the check.
CONTAINER_WAITS = 10


@unittest.skipIf(dagster is None, "requires dagster (the AWS code location's lock)")
class TheLightChecksAskWhatDagstersOwnDo(unittest.TestCase):
    """The containers' health checks in place of `dagster api grpc-health-check` and `dagster-daemon liveness-check`."""

    def ran(self, check, *arguments, stub=None, **environment):
        with tempfile.TemporaryDirectory() as folder:
            if stub is not None:
                (pathlib.Path(folder) / "psycopg2.py").write_text(stub, encoding="utf-8")
                environment["PYTHONPATH"] = folder
            return subprocess.run([sys.executable, "-c", (STACK / check).read_text(encoding="utf-8"), *arguments],
                                  env={**os.environ, **environment}, capture_output=True, check=False, timeout=60).returncode

    def asked_of(self, port):
        contract = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        kind, *command = contract["dagster"]["code_server_health_check"]
        self.assertEqual(kind, "CMD")
        return subprocess.run([*command, f"-addr=127.0.0.1:{port}"], capture_output=True, check=False,
                              timeout=CONTAINER_WAITS).returncode

    def test_a_code_server_is_healthy_only_while_it_serves_dagsters_api(self):
        servicer, server = health.HealthServicer(), grpc.server(futures.ThreadPoolExecutor(1))
        health_pb2_grpc.add_HealthServicer_to_server(servicer, server)
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        servicer.set("DagsterApi", health_pb2.HealthCheckResponse.SERVING)
        self.assertEqual(self.asked_of(port), 0)
        servicer.set("DagsterApi", health_pb2.HealthCheckResponse.NOT_SERVING)
        self.assertNotEqual(self.asked_of(port), 0)
        server.stop(None).wait()
        self.assertNotEqual(self.asked_of(port), 0)

    def test_a_code_server_that_does_not_answer_is_not_healthy(self):
        with socket.create_server(("127.0.0.1", 0)) as silent:
            self.assertNotEqual(self.asked_of(silent.getsockname()[1]), 0, "it takes the connection and says nothing")

        freed = threading.Event()

        class Stuck(health_pb2_grpc.HealthServicer):
            def Check(self, request, context):
                freed.wait(60)
                return health_pb2.HealthCheckResponse(status=health_pb2.HealthCheckResponse.SERVING)

        server = grpc.server(futures.ThreadPoolExecutor(1))
        health_pb2_grpc.add_HealthServicer_to_server(Stuck(), server)
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            self.assertNotEqual(self.asked_of(port), 0, "it speaks gRPC and its answer never comes")
        finally:
            freed.set()
            server.stop(None).wait()

    def test_the_daemon_is_healthy_only_when_the_heartbeats_say_so(self):
        asked = {f"DAGSTER_PG_{name}": "x" for name in ("HOST", "PORT", "DB", "USERNAME", "PASSWORD")}
        for beats, healthy in (([("now", True), ("now", True)], True), ([("now", True), ("now", False)], False),
                               ([("old", False)], False), ([], False),
                               # A daemon the last deploy turned off: its row stays, under the process before.
                               ([("now", True), ("now", True), ("before", False)], True)):
            stub = f"class C:\n def cursor(s): return s\n def execute(s, q): pass\n def fetchall(s): return {beats}\ndef connect(**_): return C()\n"
            self.assertEqual(self.ran("daemon-check.py", stub=stub, **asked) == 0, healthy, beats)
        # An upgrade of Dagster that moves the table or its patience fails here, before a deploy.
        self.assertEqual(DaemonHeartbeatsTable.name, "daemon_heartbeats")
        self.assertLessEqual({"daemon_id", "timestamp"}, set(DaemonHeartbeatsTable.columns.keys()))
        self.assertEqual(DEFAULT_DAEMON_HEARTBEAT_TOLERANCE_SECONDS, 30 * 60)


if __name__ == "__main__":
    unittest.main()

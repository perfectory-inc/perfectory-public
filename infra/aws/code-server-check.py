"""What `dagster api grpc-health-check` asks of the code server at the port given, without starting Dagster's command
line: that took one to two seconds of CPU every check, most of what an idle code server used (2026-12-23)."""
import sys

import grpc
from grpc_health.v1.health_pb2 import HealthCheckRequest
from grpc_health.v1.health_pb2_grpc import HealthStub

server = HealthStub(grpc.insecure_channel(f"127.0.0.1:{sys.argv[1]}"))
found = server.Check(HealthCheckRequest(service="DagsterApi"), timeout=5)
raise SystemExit(found.status != found.SERVING)

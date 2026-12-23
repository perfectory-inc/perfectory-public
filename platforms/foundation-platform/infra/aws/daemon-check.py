"""What `dagster-daemon liveness-check` asks, without starting Dagster's command line (code-server-check.py): every
daemon's heartbeat is within Dagster's 30 minutes. A row a day old is a daemon this deployment no longer runs."""
import os

import psycopg2

keys = {"host": "HOST", "port": "PORT", "dbname": "DB", "user": "USERNAME", "password": "PASSWORD"}
at = {key: os.environ["DAGSTER_PG_" + name] for key, name in keys.items()}
asked = psycopg2.connect(sslmode="require", connect_timeout=10, **at).cursor()
asked.execute(
    "SELECT bool_and(timestamp > localtimestamp - interval '30 minutes') FROM daemon_heartbeats "
    "WHERE timestamp > localtimestamp - interval '1 day'"
)
raise SystemExit(asked.fetchone()[0] is not True)

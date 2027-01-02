"""What `dagster-daemon liveness-check` asks, without starting Dagster's command line, which took one to two seconds of
CPU every check: every daemon's heartbeat is within Dagster's 30 minutes. Every daemon of one process writes that
process's id, so the rows of the newest id are the daemons that run now; one a deploy turned off keeps its last row
under an older id."""
import os

import psycopg2

keys = {"host": "HOST", "port": "PORT", "dbname": "DB", "user": "USERNAME", "password": "PASSWORD"}
at = {key: os.environ["DAGSTER_PG_" + name] for key, name in keys.items()}
asked = psycopg2.connect(sslmode="verify-full", connect_timeout=10, **at).cursor()
asked.execute(
    "SELECT daemon_id, timestamp > localtimestamp - interval '30 minutes' FROM daemon_heartbeats ORDER BY timestamp DESC"
)
beats = asked.fetchall()
raise SystemExit(not beats or not all(recent for daemon, recent in beats if daemon == beats[0][0]))

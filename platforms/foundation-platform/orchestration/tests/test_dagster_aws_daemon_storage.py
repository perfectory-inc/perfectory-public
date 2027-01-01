"""The daemon asks its database on connections it keeps, one pool for Dagster's three stores, and no other process of the
instance keeps one (foundation_dagster/daemon_storage.py, the storage deploy/dagster.yaml names); and a deployment's step
brings the database to its release's tables (infra/aws/dagster-migrate.py). On a real Postgres, which
scripts/verify/foundation-dagster-aws.sh starts beside the tests: DAGSTER_TEST_POSTGRES is its host:port.
"""

import contextlib
import os
import pathlib
import subprocess
import sys
import tempfile
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from unittest import mock

from test_dagster_aws_collectors import AWS, PLATFORM, dagster

SERVER = os.environ.get("DAGSTER_TEST_POSTGRES")
KEEPS = "DAGSTER_DAEMON_PG_CONNECTIONS"
# What the stand-in server cannot have: its certificate, and the launcher of the tasks on AWS with its monitoring.
ON_AWS_ALONE = ("run_launcher", "run_monitoring")


def eventually(said, seconds=30):
    """`said()` until it is true: a closed connection leaves the server a moment later, and a daemon beats in its turn."""
    deadline = time.monotonic() + seconds
    while not (value := said()) and time.monotonic() < deadline:
        time.sleep(0.05)
    return value


@unittest.skipIf(dagster is None, "Dagster is not installed here")
@unittest.skipIf(SERVER is None, "requires a Postgres of its own (DAGSTER_TEST_POSTGRES)")
class OnItsOwnDatabase(unittest.TestCase):
    def setUp(self):
        import psycopg2

        host, port = SERVER.split(":")
        self.server = psycopg2.connect(host=host, port=port, dbname="postgres", user="postgres", password="synthetic")
        self.addCleanup(self.server.close)
        self.server.autocommit = True
        self.database = f"dagster_{os.getpid()}_{time.monotonic_ns()}"
        self.asked(f"CREATE DATABASE {self.database}")
        self.addCleanup(self.asked, f"DROP DATABASE {self.database} WITH (FORCE)")
        self.environment = {"DAGSTER_PG_HOST": host, "DAGSTER_PG_PORT": port, "DAGSTER_PG_DB": self.database,
                            "DAGSTER_PG_USERNAME": "postgres", "DAGSTER_PG_PASSWORD": "synthetic"}

    def asked(self, sql, server=None):
        with (server or self.server).cursor() as cursor:
            cursor.execute(sql)
            return cursor.fetchall() if cursor.description else None

    def connections(self):
        """The server's processes that serve the instance now."""
        return {pid for pid, in self.asked(f"SELECT pid FROM pg_stat_activity WHERE datname = '{self.database}'")}

    def cut(self):
        """What a restart of the database does to every connection that is open."""
        self.asked(f"SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{self.database}'")

    @contextlib.contextmanager
    def process(self, ref=None, **environment):
        """The instance as a process of this environment has it: of deploy/dagster.yaml, or of the reference another
        process hands it."""
        import yaml

        config = yaml.safe_load((AWS.parent / "deploy" / "dagster.yaml").read_text(encoding="utf-8"))
        config = {name: section for name, section in config.items() if name not in ON_AWS_ALONE}
        config["storage"]["custom"]["config"]["postgres_db"]["params"]["sslmode"] = "disable"
        with tempfile.TemporaryDirectory() as home, mock.patch.dict(os.environ, self.environment | environment):
            (pathlib.Path(home) / "dagster.yaml").write_text(yaml.safe_dump(config), encoding="utf-8")
            self.home = home
            with dagster.DagsterInstance.from_ref(ref) if ref else dagster.DagsterInstance.from_config(home) as instance:
                yield instance


class TheDaemonKeepsItsConnections(OnItsOwnDatabase):
    def ask(self, instance):
        """A question of each store."""
        instance.run_storage.get_runs_count()
        instance.event_log_storage.get_pool_limits()
        instance.schedule_storage.all_instigator_state()

    def test_the_three_stores_of_the_daemon_ask_on_the_connections_it_keeps(self):
        def answered_by(connect):
            with connect() as connection:
                return connection.exec_driver_sql("SELECT pg_backend_pid() FROM pg_sleep(0.2)").scalar()

        with self.process(**{KEEPS: "2"}) as daemon, ThreadPoolExecutor(6) as threads:
            self.ask(daemon)
            self.assertTrue(eventually(lambda: len(self.connections()) <= 2), "what it opened before it kept any")
            stores = (daemon.run_storage.connect, daemon.event_log_storage.index_connection, daemon.schedule_storage.connect)
            asking = [threads.submit(answered_by, connect) for connect in stores * 2]
            most = set()
            while not all(asked.done() for asked in asking):
                most = max(most, self.connections(), key=len)
            self.assertEqual(len(most), 2, "as many as it was told, however many ask at once")
            self.assertEqual({asked.result() for asked in asking}, most)
            self.ask(daemon)
            self.assertEqual(self.connections(), most)

    def test_a_run_keeps_none_of_the_instance_the_daemon_hands_it(self):
        from dagster._serdes import deserialize_value, serialize_value

        with self.process(**{KEEPS: "2"}) as daemon:
            handed = deserialize_value(serialize_value(daemon.get_ref()))
        self.cut()
        with self.process(ref=handed) as run:
            self.ask(run)
            self.assertTrue(eventually(lambda: not self.connections()), "a connection outlived its question")

    def test_the_daemon_answers_its_next_question_after_every_connection_was_cut(self):
        with self.process(**{KEEPS: "2"}) as daemon:
            self.ask(daemon)
            self.cut()
            self.ask(daemon)
            self.assertTrue(self.connections())

    def test_the_daemons_threads_go_on_after_every_connection_was_cut(self):
        from dagster._core.workspace.load_target import EmptyWorkspaceTarget
        from dagster._daemon.controller import daemon_controller_from_instance
        from dagster._daemon.daemon import SensorDaemon
        from dagster._daemon.run_coordinator.queued_run_coordinator_daemon import QueuedRunCoordinatorDaemon

        with self.process(**{KEEPS: "2"}) as daemon, daemon_controller_from_instance(
                daemon, EmptyWorkspaceTarget(), heartbeat_interval_seconds=1,
                gen_daemons=lambda _: [SensorDaemon({}), QueuedRunCoordinatorDaemon(interval_seconds=1)]) as controller:
            def beat_since(moment):
                beats = daemon.get_daemon_heartbeats()
                return set(beats) == {"SENSOR", "QUEUED_RUN_COORDINATOR"} and all(beat.timestamp > moment for beat in beats.values())

            self.assertTrue(eventually(lambda: beat_since(0)), "the daemon started")
            self.cut()
            moment = time.time()
            self.assertTrue(eventually(lambda: beat_since(moment)), "no beat since the connections were cut")
            controller.check_daemon_threads()


class TheDatabaseHasTheReleasesTables(OnItsOwnDatabase):
    """`dagster instance migrate` as a deployment runs it. What an older database lacks here is the last change Dagster
    made to a table of Postgres: concurrency_limits.using_default_limit, of the revision after 6b7fb194ff9c."""

    def tables(self):
        """Every column and index of the database, its revision, and which of Dagster's data migrations are done."""
        import psycopg2

        environment = self.environment
        database = psycopg2.connect(host=environment["DAGSTER_PG_HOST"], port=environment["DAGSTER_PG_PORT"],
                                    dbname=self.database, user="postgres", password="synthetic")
        with contextlib.closing(database):
            return {name: self.asked(sql, database) for name, sql in {
                "columns": "SELECT table_name, column_name, data_type FROM information_schema.columns WHERE table_schema = 'public' ORDER BY 1, 2",
                "indexes": "SELECT indexdef FROM pg_indexes WHERE schemaname = 'public' ORDER BY 1",
                "revision": "SELECT version_num FROM alembic_version",
                "migrated": "SELECT name, migration_completed FROM secondary_indexes ORDER BY 1"}.items()}

    def step(self):
        text = (PLATFORM / "infra" / "aws" / "dagster-migrate.py").read_text(encoding="utf-8")
        ran = subprocess.run([sys.executable, "-c", text], capture_output=True, text=True, encoding="utf-8", check=False,
                             env={**os.environ, "DAGSTER_HOME": self.home, "PYTHONPATH": str(AWS.parent), "PYTHONUTF8": "1"})
        self.assertEqual(ran.returncode, 0, ran.stderr[-2000:])
        return ran.stdout

    def changed(self, sql):
        import psycopg2

        database = psycopg2.connect(host=self.environment["DAGSTER_PG_HOST"], port=self.environment["DAGSTER_PG_PORT"],
                                    dbname=self.database, user="postgres", password="synthetic")
        with contextlib.closing(database), database:
            self.asked(sql, database)

    def test_an_older_database_gets_its_tables_and_one_that_has_them_stays_as_it_is(self):
        with self.process() as release:
            release.run_storage.get_runs_count()
            made = self.tables()
            self.step()
            self.assertEqual(self.tables(), made, "nothing changed, so nothing is done")
            self.changed("ALTER TABLE concurrency_limits DROP COLUMN using_default_limit;"
                         "UPDATE alembic_version SET version_num = '6b7fb194ff9c'")
            self.assertNotEqual(self.tables(), made)
            self.step()
            self.assertEqual(self.tables(), made)

    def test_a_release_rolled_back_starts_on_the_tables_of_the_newer_one(self):
        with self.process() as release:
            release.run_storage.get_runs_count()
            self.changed("UPDATE alembic_version SET version_num = 'ffffffffffff'")
            newer = self.tables()
            self.assertIn("newer", self.step())
            self.assertEqual(self.tables(), newer)


if __name__ == "__main__":
    unittest.main()

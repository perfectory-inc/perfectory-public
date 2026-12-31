"""Dagster's tables on a database that has none: no process of the AWS instance looks for them
(orchestration/deploy/dagster.yaml should_autocreate_tables), and what the daemon runs before it starts
(infra/aws/daemon-tables.py) makes the ones Dagster's own default makes. The database is scripts/verify/foundation-dagster-aws.sh's.
"""

import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
import uuid

import yaml

try:
    import dagster
except ModuleNotFoundError as missing:
    if missing.name != "dagster":
        raise
    dagster = None

PLATFORM = pathlib.Path(__file__).parents[2]
SERVER = os.environ.get("DAGSTER_TEST_PG")


@unittest.skipIf(dagster is None, "requires dagster (the AWS code location's lock)")
@unittest.skipIf(SERVER is None, "requires a PostgreSQL for Dagster (DAGSTER_TEST_PG=host:port)")
class AnEmptyDatabase(unittest.TestCase):
    def setUp(self):
        import sqlalchemy

        self.sql = sqlalchemy
        self.admin = self.engine("postgres")
        self.name = f"dagster_tables_{uuid.uuid4().hex[:8]}"
        for database in (self.name, f"{self.name}_own"):
            self.statement(f"CREATE DATABASE {database}")
            self.addCleanup(self.statement, f"DROP DATABASE {database} WITH (FORCE)")
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        # The instance's own storage section; the test's server has no certificate.
        instance = yaml.safe_load((PLATFORM / "orchestration" / "deploy" / "dagster.yaml").read_text(encoding="utf-8"))
        del instance["storage"]["postgres"]["postgres_db"]["params"]
        (pathlib.Path(folder.name) / "dagster.yaml").write_text(
            yaml.safe_dump({"storage": instance["storage"], "telemetry": {"enabled": False}}), encoding="utf-8")
        host, port = SERVER.split(":")
        self.environment = {**os.environ, "DAGSTER_HOME": folder.name, "DAGSTER_PG_HOST": host, "DAGSTER_PG_PORT": port,
                            "DAGSTER_PG_DB": self.name, "DAGSTER_PG_USERNAME": "postgres",
                            "DAGSTER_PG_PASSWORD": "synthetic"}

    def engine(self, database):
        return self.sql.create_engine(f"postgresql+psycopg2://postgres:synthetic@{SERVER}/{database}",
                                      isolation_level="AUTOCOMMIT", poolclass=self.sql.pool.NullPool)

    def statement(self, text):
        with self.admin.connect() as connection:
            connection.execute(self.sql.text(text))

    def ran(self, script):
        done = subprocess.run([sys.executable, "-c", script], env=self.environment, capture_output=True, text=True,
                              encoding="utf-8", check=False, timeout=120)
        self.assertEqual(done.returncode, 0, done.stderr[-2000:])

    def tables(self, database):
        """Each table's columns, indexes and keys, the schema's revision and the finished index migrations."""
        engine = self.engine(database)
        seen = self.sql.inspect(engine)
        with engine.connect() as connection:
            def rows(query):
                return sorted(connection.execute(self.sql.text(query)).scalars())
            return ({table: ([(column["name"], str(column["type"]), column["nullable"]) for column in seen.get_columns(table)],
                             sorted(str((index["name"], index["column_names"], index["unique"])) for index in seen.get_indexes(table)),
                             sorted(str(key["name"]) for key in seen.get_foreign_keys(table)))
                     for table in seen.get_table_names()},
                    rows("SELECT version_num FROM alembic_version"),
                    rows("SELECT name FROM secondary_indexes WHERE migration_completed IS NOT NULL"))

    def test_the_daemon_s_first_step_makes_what_dagster_would(self):
        from dagster_postgres import DagsterPostgresStorage

        # An instance alone makes none.
        self.ran("from dagster import DagsterInstance\nDagsterInstance.get()")
        self.assertEqual(self.sql.inspect(self.engine(self.name)).get_table_names(), [])

        step = (PLATFORM / "infra" / "aws" / "daemon-tables.py").read_text(encoding="utf-8")
        self.ran(step)
        made = self.tables(self.name)
        DagsterPostgresStorage(f"postgresql+psycopg2://postgres:synthetic@{SERVER}/{self.name}_own")
        self.assertEqual(made, self.tables(f"{self.name}_own"))

        # On every later start the tables are there, and it changes nothing; the instance reads them.
        self.ran(step)
        self.assertEqual(self.tables(self.name), made)
        self.ran("from dagster import DagsterInstance\nassert DagsterInstance.get().get_runs_count() == 0")


if __name__ == "__main__":
    unittest.main()

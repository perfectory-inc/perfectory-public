"""The instance's storage (deploy/dagster.yaml names it): Dagster's own on Postgres, whose daemon keeps its connections.

Dagster opens a connection for every question it asks its database and keeps some in its web server alone, while its
daemon asks for every lane all day. So a process that is told how many connections it may keep asks on those and waits
for one of them when all are in use: one pool for the three stores, as the database's budget of connections counts one
number a process. The daemon's container alone is told (infra/aws/dagster.tf): a run and the code server build their
instance from the same file, for one run or one tick, and keep none. This module goes when Dagster's daemon has a
setting of its own (dagster-io/dagster#34274)."""

import os

from dagster_postgres import DagsterPostgresStorage
from dagster_postgres.utils import create_pg_engine


class DaemonPostgresStorage(DagsterPostgresStorage):
    @classmethod
    def from_config_value(cls, inst_data, config_value):
        storage = super().from_config_value(inst_data, config_value)
        if connections := os.environ.get("DAGSTER_DAEMON_PG_CONNECTIONS"):
            # Autocommit as the stores' own engines; a connection the server has closed is found before a question is
            # asked on it, and made again.
            kept = create_pg_engine(storage.postgres_url, isolation_level="AUTOCOMMIT", pool_size=int(connections),
                                    max_overflow=0, pool_pre_ping=True)
            for store in (storage.run_storage, storage.event_log_storage, storage.schedule_storage):
                store._engine = kept  # private to dagster-postgres 0.29.27: its test asks each store on this pool
        return storage


# The throwaway comparison alone: Dagster's own way for its web server, one pool a store.
_plain = DaemonPostgresStorage.from_config_value.__func__


def _hooked(cls, inst_data, config_value):
    storage = _plain(cls, inst_data, config_value)
    if os.environ.get("TRY_HOOK"):
        for store in (storage.run_storage, storage.event_log_storage, storage.schedule_storage):
            store.optimize_for_webserver(statement_timeout=0, pool_recycle=3600, max_overflow=10)
    return storage


DaemonPostgresStorage.from_config_value = classmethod(_hooked)

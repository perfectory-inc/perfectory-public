"""Dagster's own tables, made where there are none, before the daemon starts: every process of the instance is told not to
look for them (orchestration/deploy/dagster.yaml should_autocreate_tables), and a storage built with its default does."""
from dagster import DagsterInstance

with DagsterInstance.get() as instance:
    for storage in (instance.run_storage, instance.event_log_storage, instance.schedule_storage):
        type(storage)(storage.postgres_url)

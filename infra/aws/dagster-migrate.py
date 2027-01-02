"""`dagster instance migrate`, which a deployment runs once for each new Dagster, before its services start (dagster.tf
dagster_migrate). A database that has the release's tables stays as it is."""
from alembic.util.exc import CommandError
from dagster import DagsterInstance

with DagsterInstance.get() as instance:
    try:
        instance.upgrade(print)
    except CommandError as error:
        # A release that was rolled back to meets the tables of the newer one, and Alembic knows no way back from them.
        if "Can't locate revision" not in str(error):
            raise
        print(f"the tables are of a newer Dagster and stay as they are: {error}")

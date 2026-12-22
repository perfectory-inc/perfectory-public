"""A lane's read credential command as an AWS profile, for DuckDB (coordinator 2026-12-22).

The SDK in the publisher runs a credential command itself; DuckDB takes the name of an AWS profile that holds it
(https://duckdb.org/docs/2.0/core_extensions/aws, CHAIN 'process', PROFILE), and with REFRESH auto runs it again when the
store refuses the keys, so a statement may outlive them (R2's last an hour). The file names that profile alone and no
default one, so the task role's default chain passes it by.

Dagster-free: the default CI runner's tests (test_aws_*) import it."""

import pathlib

PROFILE = "lakehouse-reader"


def environment(work, command, variable):
    """What a run whose read credential command is `command` is given beside it: the AWS config file written under
    `work` with the command as its one profile, and in `variable` that profile's name. A run without one, nothing."""
    if not command:
        return {}
    path = pathlib.Path(work) / "aws-config"
    path.write_text(f"[profile {PROFILE}]\ncredential_process = {command}\n", encoding="utf-8")
    return {"AWS_CONFIG_FILE": str(path), variable: PROFILE}

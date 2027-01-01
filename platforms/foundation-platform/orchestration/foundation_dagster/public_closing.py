"""What a person's run of the closing lane closes or opens (contract collect.lanes.public_closing, the publisher's
public_closing_lane.rs): launch-run's `close` or `open`, one thing by the columns of silver.public_closing that name it.

It is the run's config, which its command reads as `<env_prefix>_REQUEST` (sido_partitions.RunScope), and never a tag, a
log line or a result: what was closed is in the run, its file of Bronze and the table alone. Such a run waits for no
code version's approval (code_change.held), since it builds nothing anew: what must close closes under any code.

Dagster-free: launch-run and the default CI runner's tests (test_aws_*) import it."""

import json

NAME = "public_closing"
WORDS = ("close", "open")
COLUMNS = ("court_office_code", "case_no", "cltr_mng_no", "lane", "place_id", "file_hash")


def run_config(lane, args):
    """launch-run's run config of a closing or an opening, else empty; ValueError for one of another lane, or one that
    names no thing. The command says which columns name one."""
    asked = [word for word in WORDS if word in args]
    if not asked:
        return {}
    if lane != NAME:
        raise ValueError(f"close and open are the lane {NAME}'s alone")
    thing = args[asked[0]]
    if len(asked) != 1 or not isinstance(thing, dict) or not thing or not set(thing) <= set(COLUMNS) \
            or not all(isinstance(value, str) and value.strip() for value in thing.values()):
        raise ValueError(f"a run closes or opens one thing, named by some of {list(COLUMNS)}, each a text")
    return {"ops": {NAME: {"config": {"request": json.dumps({asked[0]: thing}, sort_keys=True)}}}}

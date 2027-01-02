"""What a person asks of the lane that puts an edition in service (contract collect.lanes.serving_edition_switch, the
publisher's serving_edition_lane.rs), by one word of launch-run: `rehearse` looks at what is built of the next edition and
leaves the one in service; `back_to_edition` (its name) and `back_to_list` (`dataset` and `list`) put in service what was
there before; `let_go` lets runs move on from what was taken back. A run that is told nothing switches once all is there.

It is the run's config, which its command reads as `<env_prefix>_REQUEST` (sido_partitions.RunScope) and judges: the names
to go back to are in serving/edition.json and in the last run's result (`pointer`).

Dagster-free: launch-run and the default CI runner's tests (test_aws_*) import it."""

import json

NAME = "serving_edition_switch"
WORDS = {"rehearse": bool, "let_go": bool, "back_to_edition": str, "back_to_list": dict}


def run_config(lane, args):
    """launch-run's run config of what a person asks, else empty; ValueError for a word of another lane, for two of them,
    or for one that says nothing."""
    asked = {word: args[word] for word in WORDS if word in args}
    if not asked:
        return {}
    if lane != NAME:
        raise ValueError(f"{', '.join(WORDS)} are the lane {NAME}'s alone")
    [(word, thing), *more] = asked.items()
    if more or not isinstance(thing, WORDS[word]) or not thing:
        raise ValueError("one thing is asked: rehearse or let_go, true; back_to_edition, its name; or back_to_list, its "
                         "dataset and list")
    request = json.dumps({word: None if thing is True else thing}, sort_keys=True)
    return {"ops": {NAME: {"config": {"request": request}}}}

"""Which failures of a lane's step pass, and which the same code and inputs meet again: the lanes' one classification, and
how Dagster is told of it (its RetryPolicy, its run retries). collect_lane gives every caller these names.

Dagster-free until a Failure is made: the default CI runner's tests (test_aws_*) import it."""

from foundation_dagster import run_sizes


def step_retry(platform):
    """The one retry of every lane's step (contract `collect.step_retry`), as
    Dagster's RetryPolicy arguments: the attempts, the base wait in seconds, and the names of its Backoff and Jitter.
    Dagster's run retries (dagster.yaml run_retries) start a failed run again, unless a step of it failed
    deterministically (deterministic_failure)."""
    retry = platform["collect"]["step_retry"]
    return {"max_retries": retry["max_retries"], "delay": retry["delay_seconds"], "backoff": retry["backoff"],
            "jitter": retry["jitter"]}


# A refusal of the inputs, which a retry refuses again: sysexits' EX_DATAERR, foundation_publisher_core::refusal's code.
REFUSED_EXIT = 65
# SIGKILL, as Popen (-9) and as a shell (128 + 9) report it; the publisher exits as the shell would when its engine is out of
# memory, and with EX_CANTCREAT when the engine has no more room on the disk (foundation_publisher_core::refusal).
OOM_KILLED = (-9, 137)
NO_ROOM_EXIT = 73
# The part of its task's size that a command which exited so was short of.
SHORT_OF = {**dict.fromkeys(OOM_KILLED, run_sizes.MEMORY), NO_ROOM_EXIT: run_sizes.DISK}


def met_again(report):
    """Whether the command said, or its kill shows, that the same code and inputs end the same way in the same size."""
    return report is not None and (report.code in SHORT_OF or report.code == REFUSED_EXIT)


def larger_helps(report, tags):
    """Whether the command was short of a part of its task's size, and a task may have more of it than the run's `tags` gave."""
    if report is None or report.code not in SHORT_OF:
        return False
    size, short = (run_sizes.task_size if report.in_task else run_sizes.own_size)(tags), SHORT_OF[report.code]
    return size is not None and size[short] < run_sizes.LARGEST[short]


def retried_in_run(load, report):
    """Whether a failed step runs again within its run (the lane's RetryPolicy, step_retry): the lanes' one
    classification of a failure as passing or deterministic.

    - The platform's: the command did not run (an AWS call before it failed: `report` is None), or a signal other than
      SIGKILL ended it (a lost worker's SIGTERM; a negative code), or it is not known how it exited. Retried.
    - Out of memory or of disk (SHORT_OF): the same command in the same task meets the same limit. Not retried in it;
      Dagster's run retry gives it twice as much (deterministic_failure, run_sizes.py).
    - A refusal of its inputs (REFUSED_EXIT): the command says a retry refuses again. Not retried.
    - Any other exit of a load: not retried within the run. its condition (starts.load) asks for the load again at the waiting
      cron's next tick, within the retry budget (FAILED_RUNS), and that is the retry a passing outage needs; within
      the run the RetryPolicy only ran a deterministic failure five times (2026-12-10..11: about 51 minutes a failed
      bake run, 81 such failures in a day, some 37 vCPU-h). A collector's is retried: nothing asks for it again before
      its next beat, and it resumes from the state it saved."""
    if report is None or report.code is None:
        return True
    if met_again(report):
        return False
    if report.code < 0:
        return True
    return not load


# Dagster's run tag that keeps its run retries (dagster.yaml run_retries) off a run whose step failed: read when the run
# fails, to set dagster/will_retry (dagster 1.13.27 _core/execution/retries.py auto_reexecution_should_retry_run).
NO_RUN_RETRY = {"dagster/retry_on_asset_or_op_failure": "false"}


def no_run_retry(context):
    """Keeps Dagster's run retry off this run (NO_RUN_RETRY): a step of it failed in a way a later run meets again.
    Dagster's run retry does not read a step's Failure(allow_retries=False); its own tag on the run is the switch."""
    context.instance.add_run_tags(context.run.run_id, NO_RUN_RETRY)


PLAN_TAG = "perfectory-platform/approved-rebuild"  # a run of the approved plan (approved_rebuilds.py)


def deterministic_failure(context, message, report=None):
    """The Failure of a step that would meet the same stop again: its command broke its contract with the step (a report
    without what it owes, of another partition), or what it waits for does not come in minutes. Retried neither in the
    run (W145) nor by Dagster's run retries (no_run_retry). One that a larger task may end otherwise (`report`) says on the
    run what it was short of, and the run's retry, or else its lane's next run, gets twice that (run_sizes.next_size).
    A load's condition (starts.load) asks for one whose exit may pass; it is stopped while the approved plan runs, so there (PLAN_TAG) the
    run retries take it (approved_rebuilds.py)."""
    from dagster import Failure

    tags = context.run.tags
    if larger_helps(report, tags):
        short = run_sizes.TASK_SHORT_TAG if report.in_task else run_sizes.SHORT_TAG
        context.instance.add_run_tags(context.run.run_id, {short: SHORT_OF[report.code]})
    elif report is None or PLAN_TAG not in tags or not retried_in_run(False, report):
        no_run_retry(context)
    return Failure(message, allow_retries=False)

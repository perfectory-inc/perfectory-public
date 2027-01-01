"""How large a run's ECS task is. Nobody writes a size: where a run enters the queue (run_coordinator.py) it takes the one its
lane's run before it had. That one was short of memory or of disk: twice as much of that part, and no more of the other. No run
before it: FIRST.

It imports neither Dagster nor our code: the Dagster image, which holds no location's code, holds this file."""

import json

# Fargate's CPU units up to the most a lane gets, and the most whole GiB of memory each takes. What does not fit the largest is
# read whole into memory by its code, which a larger task would only hide.
MOST_GIB = {256: 2, 512: 4, 1024: 8, 2048: 16, 4096: 16}
MEMORY, DISK = "memory", "ephemeral_storage_gib"
FIRST = {"cpu": 1024, MEMORY: 6144, DISK: 21}  # 21: the least disk Fargate takes when it is told
LARGEST = {"cpu": 4096, MEMORY: 16384, DISK: 200}

# The run's tags (the UI filters by them). Its job gives these (collect_lane.run_tags): its lane, or its kind when it is no
# lane's; that it starts a task of its own; the most it may cost, and the hourly price of what it holds beside its tasks.
LANE_TAG, KIND_TAG = "perfectory-platform/lane", "perfectory-platform/kind"
STARTS_TASK_TAG = "perfectory-platform/starts-task"
MAX_COST_TAG, BESIDE_TAG = "perfectory-platform/max-cost-usd", "perfectory-platform/beside-hourly-usd"
# What dagster-aws's launcher reads of a run (0.29.27 ecs/launcher.py), by the size's part, and the size of the task the run
# starts and waits for, which the run reads (task_lane.py).
OWN = {"cpu": "ecs/cpu", MEMORY: "ecs/memory", DISK: "ecs/ephemeral_storage"}
TASK_SIZE_TAG = "perfectory-platform/task-size"
# The part of its size that a command of the run was short of, in the run's own task and in the one it started
# (step_failures.deterministic_failure).
SHORT_TAG, TASK_SHORT_TAG = "perfectory-platform/short-of", "perfectory-platform/task-short-of"


def own_tags(size):
    """The tags that give a run's own task `size`."""
    return {tag: str(size[part]) for part, tag in OWN.items()}


def own_size(tags):
    """The size a run's tags gave its own task, or None: it was given none."""
    if not all(tags.get(OWN[part]) for part in ("cpu", MEMORY)):
        return None
    return {part: int(tags.get(tag) or FIRST[part]) for part, tag in OWN.items()}


def task_size(tags):
    """The size a run's tags give the task it starts, or None."""
    return json.loads(tags[TASK_SIZE_TAG]) if tags.get(TASK_SIZE_TAG) else None


def next_size(size, short):
    """The size of the run after one of `size`, None when there was none, that was `short` of that part of it, if of any."""
    if size is None:
        return dict(FIRST)
    if not short:
        return size
    grown = {**size, short: min(2 * size[short], LARGEST[short])}
    enough = (cpu for cpu, most in MOST_GIB.items() if cpu >= size["cpu"] and most * 1024 >= grown[MEMORY])
    return {**grown, "cpu": next(enough, size["cpu"])}


def hourly_usd(size, price):
    """The on-demand Fargate price of an hour of a task of `size` at `price` (its vcpu_hour_usd and gb_hour_usd); the disk
    past Fargate's 20 GiB, about a fortieth more, is not counted."""
    return size["cpu"] / 1024 * price["vcpu_hour_usd"] + size[MEMORY] / 1024 * price["gb_hour_usd"]


def run_hourly_usd(tags, price):
    """The price of an hour of a run of these tags: its own task, the one it starts, and what it holds beside them."""
    return (sum(hourly_usd(size, price) for size in (own_size(tags), task_size(tags)) if size)
            + float(tags.get(BESIDE_TAG) or 0))

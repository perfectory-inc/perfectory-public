"""What a lane's command used of its task: the numbers its size is set from (collect_lane.memory_facts records them)."""

import contextlib
import shutil
import threading

# How often the disk is read: a spool that comes and goes between two readings is missed.
DISK_SECONDS = 5


def hourly_usd(task, price):
    """The on-demand Fargate price of an hour of a task (its cpu units and memory MiB) at the contract's prices
    (checks.code_changed); its disk past Fargate's 20 GiB, about a fortieth more, is not counted."""
    return task["cpu"] / 1024 * price["vcpu_hour_usd"] + task["memory"] / 1024 * price["gb_hour_usd"]


def command_usage():
    """What the commands this process ran and reaped used, as the kernel counted it (getrusage RUSAGE_CHILDREN): the peak
    resident memory in KiB and the CPU seconds."""
    try:
        import resource
    except ImportError:  # Unix only: the run's container has it; a Windows laptop running the tests has no count.
        return {}
    used = resource.getrusage(resource.RUSAGE_CHILDREN)
    return {"peak_rss_kib": used.ru_maxrss, "cpu_seconds": round(used.ru_utime + used.ru_stime, 1)}


@contextlib.contextmanager
def measured(work):
    """{Report field: value} of the command launched inside, filled when it ends, whichever launcher ran it. The disk is
    the most the file system of `work` held (the task's own disk, its image and other files with it) and its size: the
    kernel keeps no peak of it, so a thread reads it."""
    used, ended, peak = {}, threading.Event(), [0]

    def read():
        peak[0] = max(peak[0], shutil.disk_usage(work).used)

    def watch():
        while not ended.wait(DISK_SECONDS):
            read()

    read()
    watcher = threading.Thread(target=watch, daemon=True)
    watcher.start()
    try:
        yield used
    finally:
        ended.set()
        watcher.join()
        read()
        used.update(command_usage(), peak_disk_mib=peak[0] // 1024 ** 2, disk_mib=shutil.disk_usage(work).total // 1024 ** 2)

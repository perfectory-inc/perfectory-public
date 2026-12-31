"""Runs the Dagster daemon as its command does, beside a thread that tells whose CPU it is: every 10 ms each thread's own
CPU time (/proc/self/task/<id>/schedstat) since the last look goes to the functions on its stack. Written every 10 s, cumulative."""
import collections
import json
import os
import pathlib
import sys
import threading
import time

OUT = pathlib.Path(os.environ["SAMPLES"])
threads, within, own = collections.Counter(), collections.Counter(), collections.Counter()


def named(frame):
    code = frame.f_code
    return f"{code.co_filename.rsplit('/site-packages/', 1)[-1].removeprefix('/usr/local/lib/python3.14/')}:{code.co_qualname}"


def watch():
    me, last, written = threading.get_native_id(), {}, time.monotonic()
    while True:
        time.sleep(0.01)
        frames = sys._current_frames()
        for thread in threading.enumerate():
            task = thread.native_id
            if task is None or task == me:
                continue
            try:
                used = int(pathlib.Path(f"/proc/self/task/{task}/schedstat").read_text().split()[0])
            except OSError:
                continue
            spent, last[task] = used - last.get(task, 0), used
            if spent <= 0:
                continue
            name = thread.name.split("_")[0] if thread.name.startswith("ThreadPool") else thread.name
            threads[name] += spent
            frame, seen = frames.get(thread.ident), set()
            if frame:
                own[f"{name}\t{named(frame)}"] += spent
            while frame:
                seen.add(named(frame))
                frame = frame.f_back
            for each in seen:
                within[f"{name}\t{each}"] += spent
        if time.monotonic() - written > 10:
            written = time.monotonic()
            told = {"at": time.time(), "process": time.process_time_ns(), "threads": threads, "within": within, "own": own,
                    "sampler": int(pathlib.Path(f"/proc/self/task/{me}/schedstat").read_text().split()[0])}
            half = OUT.with_suffix(".half")
            half.write_text(json.dumps(told))
            half.rename(OUT)


threading.Thread(target=watch, name="sampler", daemon=True).start()
from dagster._daemon.cli import cli  # noqa: E402

sys.argv = ["dagster-daemon", "run", "-w", "/opt/dagster/workspace.yaml"]
cli()

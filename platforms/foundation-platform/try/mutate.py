"""Each change below must make its test fail: a test that passes without what it is for tests nothing."""

import json
import subprocess
import sys

missed = 0
for one in json.load(open(sys.argv[1], encoding="utf-8")):
    if one["package"] != sys.argv[2]:
        continue
    with open(one["file"], encoding="utf-8") as file:
        text = file.read()
    assert text.count(one["old"]) == 1, (one["file"], text.count(one["old"]), one["old"])
    with open(one["file"], "w", encoding="utf-8") as file:
        file.write(text.replace(one["old"], one["new"]))
    run = subprocess.run(
        ["cargo", "test", "-p", one["package"], "--no-default-features", "--bins" if "outbox" in one["package"] else "--lib", one["test"]], capture_output=True, text=True
    )
    with open(one["file"], "w", encoding="utf-8") as file:
        file.write(text)
    caught = "test result: FAILED" in run.stdout
    print("caught" if caught else "MISSED", one["test"], "|", one["why"], flush=True)
    if not caught:
        missed += 1
        print((run.stdout + run.stderr)[-3000:], flush=True)
sys.exit(missed)

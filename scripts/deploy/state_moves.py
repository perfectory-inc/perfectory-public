"""Moves resources from one AWS stack's state to another's, before the plan, when their declarations moved from one
stack's directory to the other's (contract state.moves: the two states). A move writes only the two state objects; AWS's
resources are not touched, and what a state alone knows stays: a write-only secret's version (an `import` would read the
value into the state and then write a new one) and a one-off step's trigger (an `import` would run it again).

Which way is read from the files, so a revert of the commit that moved the declarations moves the resources back: a stack
takes what its files declare, the other state holds and the other stack's files (none, when the stack is gone) do not.
A plan moves copies on its own disk and is made from them, so a branch shows what the move leaves to change. An apply
holds both states' locks, writes the state that takes first and the one that gives second: a run that stops between leaves
the resource in both, and the next one takes it out of the second.
Deleted with contract state.moves once infra/aws is split.
"""

from __future__ import annotations

import datetime
import json
import pathlib
import re
import subprocess
import sys
import uuid
from typing import Callable

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

DECLARES = re.compile(r'^(resource|module) "([^"]+)"(?: "([^"]+)")? \{', re.MULTILINE)


def declared(directory: pathlib.Path | None) -> set[str]:
    """`<type>.<name>` and `module.<name>` of every block in the stack's files; none for a stack that is gone."""
    files = directory.glob("*.tf") if directory else ()
    return {f"module.{kind}" if block == "module" else f"{kind}.{name}"
            for path in files for block, kind, name in DECLARES.findall(path.read_text(encoding="utf-8"))}


def held(state: str) -> set[str]:
    """The same names of what a state holds (data sources left out: a plan reads them again)."""
    resources = json.loads(state).get("resources", []) if state.strip() else []
    return {".".join(re.split(r"[.\[]", each["module"])[:2]) if each.get("module") else f"{each['type']}.{each['name']}"
            for each in resources if each["mode"] == "managed"}


class States:
    """The state objects of one bucket, through OpenTofu (pull, push) and S3's conditional write (the backend's lock)."""

    def __init__(self, c: dict, work: pathlib.Path, env: dict, tofu: str, aws: Callable[..., str]):
        self.c, self.work, self.tofu, self.aws = c, work, tofu, aws
        self.env = {key: value for key, value in env.items() if key != "TF_DATA_DIR"}

    def run(self, directory: pathlib.Path, *args: str) -> str:
        done = subprocess.run([self.tofu, *args], cwd=directory, env=self.env, capture_output=True, text=True,
                              encoding="utf-8", check=False)
        if done.returncode != 0:
            raise SystemExit(f"FAIL state-moves: tofu {' '.join(args[:2])}: {redact(done.stderr).strip()[-600:]}")
        return done.stdout

    def root(self, key: str) -> pathlib.Path:
        directory = self.work / key.split("/")[0]
        if not (directory / ".terraform").exists():
            directory.mkdir(parents=True, exist_ok=True)
            backend = {"bucket": self.c["state"]["bucket"], "key": key, "region": self.c["region"], "use_lockfile": True,
                       "encrypt": True, "allowed_account_ids": [self.c["account"]["id"]]}
            (directory / "main.tf.json").write_text(json.dumps({"terraform": {"backend": {"s3": backend}}}), encoding="utf-8")
            self.run(directory, "init", "-input=false", "-no-color")
        return directory

    def pull(self, key: str) -> str:
        """The state, or nothing when there is none: OpenTofu then prints a state without a lineage."""
        text = self.run(self.root(key), "state", "pull")
        return text if text.strip() and json.loads(text)["lineage"] else ""

    def push(self, key: str, path: pathlib.Path) -> None:
        self.run(self.root(key), "state", "push", "-lock=false", str(path))

    def version(self, key: str, state: str) -> str:
        """The object's version now (the bucket is versioned), what a hand would put back."""
        if not state.strip():
            return "none yet"
        return json.loads(self.aws("s3api", "head-object", "--bucket", self.c["state"]["bucket"], "--key", key))["VersionId"]

    def lock(self, key: str) -> str:
        """Hold the state as the S3 backend does: <key>.tflock, written only when there is none."""
        info = {"ID": str(uuid.uuid4()), "Operation": "state move", "Info": "", "Who": "aws-stack.py", "Version": "",
                "Created": datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z"),
                "Path": f"{self.c['state']['bucket']}/{key}"}
        body = self.work / "lock.json"
        body.write_text(json.dumps(info), encoding="utf-8")
        self.aws("s3api", "put-object", "--bucket", self.c["state"]["bucket"], "--key", f"{key}.tflock", "--body", str(body),
                 "--if-none-match", "*")
        return f"{key}.tflock"

    def unlock(self, name: str) -> None:
        self.aws("s3api", "delete-object", "--bucket", self.c["state"]["bucket"], "--key", name)

    def moved(self, names: list[str], here: str, there: str) -> tuple[pathlib.Path, pathlib.Path]:
        """Both states as files, with `names` taken out of `there` and put in `here`."""
        ours, theirs = self.work / "takes.json", self.work / "gives.json"
        for path, text in ((ours, here), (theirs, there)):
            path.unlink(missing_ok=True)
            if text.strip():
                path.write_text(text, encoding="utf-8")
        both = sorted(set(names) & held(here))
        if both:
            self.run(self.work, "state", "rm", f"-state={theirs}", *both)
        for name in sorted(set(names) - set(both)):
            self.run(self.work, "state", "mv", f"-state={theirs}", f"-state-out={ours}", name, name)
        return ours, theirs


def settle(states: States, name: str, key: str, other: str, files: pathlib.Path, others: pathlib.Path | None,
           plan: bool) -> pathlib.Path | None:
    """Before stack `name` is planned: move what its files took from the other stack. A plan's result is the local state
    to plan from, None when nothing moves; an apply writes the two states."""
    def moves(here: str, there: str) -> tuple[list[str], list[str]]:
        mine, theirs = declared(files), declared(others)
        return sorted(held(there) & mine - theirs), sorted(held(here) & theirs - mine)

    here, there = states.pull(key), states.pull(other)
    takes, gives = moves(here, there)
    if plan:
        if takes:
            print(f"aws-stack: {name} takes {len(takes)} resources from {other}; planned from a local copy", flush=True)
            return states.moved(takes, here, there)[0]
        if gives:
            print(f"aws-stack: {name} gives {len(gives)} resources to {other}; planned from a local copy", flush=True)
            return states.moved(gives, there, here)[1]
        return None
    if gives:
        raise SystemExit(f"FAIL state-moves: {name} still holds {len(gives)} resources another stack now declares "
                         f"({', '.join(gives[:5])}); the stack of {other} takes them first, by its own apply")
    if not takes:
        return None
    locks: list[str] = []
    try:
        for each in sorted((key, other)):
            locks.append(states.lock(each))
        here, there = states.pull(key), states.pull(other)
        takes, _ = moves(here, there)
        print(f"aws-stack: {name} takes {len(takes)} resources from {other}. The states before it: {key} "
              f"{states.version(key, here)}, {other} {states.version(other, there)}", flush=True)
        ours, theirs = states.moved(takes, here, there)
        if set(takes) - held(ours.read_text(encoding="utf-8")) or set(takes) & held(theirs.read_text(encoding="utf-8")):
            raise SystemExit("FAIL state-moves: the moved copies do not hold what they should; nothing was written")
        states.push(key, ours)
        states.push(other, theirs)
    finally:
        for lock in locks:
            states.unlock(lock)
    return None

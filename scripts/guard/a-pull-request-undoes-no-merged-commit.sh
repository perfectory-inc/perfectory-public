#!/usr/bin/env bash
# Prevents: a change (a pull request or a landed branch) that silently undoes a commit merged to main before it. 2026-11-27 #1780 (a
# data.go.kr download fix of four files) deleted all 13 files #1777 (the Lakekeeper dev rig) had merged an
# hour earlier: its branch began before #1777, and the author squashed it with `git fetch origin main &&
# git reset --soft origin/main && git commit`, which keeps the old branch's tree on the new base. Every
# check passed and review saw only the PR's own subject; W109c found it and restored it in #1784.
# Re-merging such a head shows nothing wrong: the undo is inside the head commit itself.
#
# 2026-12-20 be8c95f1f8 did the same on main through `ci_wait --land`, undoing 9a530ed60d's 51 files, and this
# guard passed it twice: a branch push has no pull request base, so it compared nothing, and its count was of the
# lines a commit added, while 9a530ed60d mostly deleted (+522 -3222) and the undo put those lines back.
#
# The rule: against the base (CHANGE_SCOPE_BASE, else origin/main), a commit reachable from the fork point and
# committed within LOOKBACK_DAYS before it is undone in a file when its patch of that file applies forward to the
# head and not in reverse there (the file is as it was before the commit) and in reverse at the fork (the commit's
# change was there); git apply judges each, context and all. MIN_LINES or more of its changed lines undone, not counting a line the head
# adds back elsewhere (moved, as #1786 moved #1775's rig into one stack) or the commit itself only moved, fail. A deliberate revert says so: a
# commit message in the change, or its squash message (the pull request's title and body), names the commit as
# `Reverts <sha>` (7+ hex characters), `Reverts #<pull request>` or git's own `This reverts commit <sha>`; and
# undoing a `git revert` commit lands its commit again.
set -euo pipefail
cd "${1:-$(dirname "$0")/../..}"
base="${CHANGE_SCOPE_BASE:-}"
head="${CHANGE_SCOPE_HEAD:-HEAD}"
if [ -z "$base" ] || [ -z "${base//0/}" ]; then
  base="$(git rev-parse -q --verify "origin/main^{commit}" || true)"
fi
if [ -z "$base" ]; then
  echo "OK a-pull-request-undoes-no-merged-commit: no base to compare with"
  exit 0
fi
if ! fork="$(git merge-base "$base" "$head")"; then
  echo "FAIL a-pull-request-undoes-no-merged-commit: cannot compare $head with base $base" >&2
  exit 1
fi
python3 -I -B - "$fork" "$head" <<'PY'
import datetime
import os
import re
import subprocess
import sys
import tempfile

fork, head = sys.argv[1:3]
LOOKBACK_DAYS = 14
MIN_LINES = 5
NAMED = re.compile(r"(?:Reverts|This reverts commit)\s+#?([0-9a-fA-F]{7,40}|\d+)")
PULL = re.compile(r"\(#(\d+)\)\s*$")


def git(*args, stdin=None):
    return subprocess.run(["git", *args], input=stdin, capture_output=True, check=True).stdout.decode("utf-8", "replace")


def lines(diff):
    """{path: (added lines, deleted lines)} of a unified diff, blank lines left out."""
    found, path = {}, None
    for line in diff.splitlines():
        if line.startswith("diff --git "):
            path = line.split(" b/", 1)[1] if " b/" in line else None
            found.setdefault(path, (set(), set()))
        elif path is None or line.startswith(("+++", "---")):
            continue
        elif line.startswith("+") and line[1:].strip():
            found[path][0].add(line[1:])
        elif line.startswith("-") and line[1:].strip():
            found[path][1].add(line[1:])
    return found


def prefetch(raw):
    """Fetches every blob the history read below needs in one request, as git's own partial clone does
    (`fetch --filter=blob:none --stdin <promisor>`): a blobless checkout otherwise fetches each commit's blobs
    by itself. Measured 2026-11-28 on a blobless clone: 125 commits of the platform definition, 93 s cold
    and 1 s warm; CI took 33 s of a 20 s budget (#1791). `--raw` reads only trees, which the clone has.
    A full clone has no promisor remote and fetches nothing."""
    remotes = [line.split(".")[1] for line in subprocess.run(
        ["git", "config", "--get-regexp", r"^remote\..*\.promisor$"], capture_output=True, text=True).stdout.splitlines()
        if line.endswith(" true")]
    blobs = {field for line in raw.splitlines() if line.startswith(":")
             for field in line.split()[2:4] if field.strip("0")}
    if remotes and blobs:
        subprocess.run(["git", "-c", "fetch.negotiationAlgorithm=noop", "fetch", "-q", "--no-tags",
                        "--no-write-fetch-head", "--recurse-submodules=no", "--filter=blob:none", "--stdin",
                        remotes[0]], input=("\n".join(sorted(blobs)) + "\n").encode(), capture_output=True, check=False)


def is_named(sha, subject, named):
    """Whether a message of the pull request names this commit as reverted: by its sha (7+ characters) or by
    the pull request number its squash subject ends with, `(#N)`."""
    pull = PULL.search(subject)
    return any((len(name) >= 7 and sha.lower().startswith(name.lower())) or (pull is not None and pull.group(1) == name)
               for name in named)


changed = lines(git("diff", "--no-renames", "-U0", fork, head))
if not changed:
    print("OK a-pull-request-undoes-no-merged-commit: the change touches no line")
    sys.exit(0)
added_anywhere = set().union(*(add for add, _ in changed.values()))
named = set(NAMED.findall(git("log", "--format=%B", f"{fork}..{head}")))
forked = datetime.datetime.fromtimestamp(int(git("show", "-s", "--format=%ct", fork).strip()), datetime.timezone.utc)
since = (forked - datetime.timedelta(days=LOOKBACK_DAYS)).strftime("%Y-%m-%dT%H:%M:%SZ")
# Only the files the change touches can undo anything, so only their history is read, in one process: a CI
# checkout is blobless, and one log fetches its blobs in batches (2026-11-28 #1790: 30 s of a 20 s budget).
# The paths go on stdin (`log --stdin`): a change of hundreds of files is past Windows' command line (19708123b1).
revs_and_paths = "\n".join([fork, "--", *sorted(changed)]).encode("utf-8", "surrogateescape") + b"\n"
prefetch(git("log", "--stdin", f"--since={since}", "--raw", "--no-abbrev", "--no-renames", "--format=", stdin=revs_and_paths))
recent = git("log", "--stdin", f"--since={since}", "--patch", "--no-renames", "--format=%x00%H%x09%s",
             stdin=revs_and_paths).split("\x00")[1:]


def applies(sections, index, reverse):
    """The positions in `sections` (one file's patch each) that git apply takes on the tree in `index`. One
    process: `--check -v` names every file in order, `Checking patch`, and an `error:` after it fails it."""
    out = subprocess.run(["git", "apply", "--cached", "--check", "-v", *(["-R"] if reverse else []), "-"],
                         input="".join(sections).encode("utf-8", "surrogateescape"), capture_output=True,
                         env={**os.environ, "GIT_INDEX_FILE": index}, check=False).stderr.decode("utf-8", "replace")
    at, failed = -1, set()
    for line in out.splitlines():
        if line.startswith("Checking patch "):
            at += 1
        elif line.startswith("error: ") and at >= 0:
            failed.add(at)
    return [i for i in range(at + 1) if i not in failed]


undone = []
with tempfile.TemporaryDirectory() as scratch:
    indexes = {}
    for name, tree in (("head", head), ("fork", fork)):
        indexes[name] = os.path.join(scratch, name)
        subprocess.run(["git", "read-tree", tree], env={**os.environ, "GIT_INDEX_FILE": indexes[name]}, check=True)
    for entry in recent:
        header, _, patch = entry.partition("\n")
        sha, _, subject = header.partition("\t")
        # Undoing a revert lands its commit again: the usual way back after a revert (b3bc59c63d, a1cfeaceb3).
        if is_named(sha, subject, named) or subject.startswith('Revert "'):
            continue
        sections = [f"diff --git {s.rstrip(chr(10))}\n" for s in ("\n" + patch).split("\ndiff --git ")[1:]]
        forward = applies(sections, indexes["head"], reverse=False)
        if not forward:
            continue
        # Applying forward again is not enough: a hunk whose added block ends like its own context applies a second
        # time below itself (e00f450438's statement, 2026-12-20). The change must also be gone from the head.
        kept = [sections[i] for i in forward]
        present = set(applies(kept, indexes["head"], reverse=True))
        kept = [s for i, s in enumerate(kept) if i not in present]
        theirs = lines("".join(kept[i] for i in applies(kept, indexes["fork"], reverse=True))) if kept else {}
        if not theirs:
            continue
        # The line that decides: an added line no longer in the head's file, a deleted one in it again. git apply
        # finds where; its context can match a second place (d5ce43ba19's block applied again below itself once
        # 19708123b1 edited one of its lines). A line the commit only moved is not its change: 236f594756 moved two
        # examples into contracts/, and deleting them later deletes old content (34ec5160ac, 2026-12-20).
        whole = lines(git("show", "--no-renames", "-U0", "--format=", sha)).values()
        moved_in = set().union(*(gone for _, gone in whole))
        moved_out = set().union(*(add for add, _ in whole))
        count = 0
        for path, (add, gone) in theirs.items():
            now = set(subprocess.run(["git", "show", f"{head}:{path}"], capture_output=True, check=False)
                      .stdout.decode("utf-8", "replace").splitlines())
            count += len(add - now - added_anywhere - moved_in) + len((gone & now) - moved_out)
        if count >= MIN_LINES:
            undone.append(f"{sha[:12]} ({count} changed lines undone in {len(theirs)} file(s)): {subject}")
if undone:
    sys.exit("FAIL a-pull-request-undoes-no-merged-commit: this change undoes earlier commits:\n  "
             + "\n  ".join(undone)
             + "\nIf the branch began before them, rebase it on origin/main (never `reset --soft` onto a newer "
             "base: squash against `git merge-base HEAD origin/main`). If the revert is meant, run `git revert`, or "
             "name each commit as `Reverts <sha>` in the reverting commit's message.")
print(f"OK a-pull-request-undoes-no-merged-commit ({len(recent)} recent commits on the files it changes)")
PY

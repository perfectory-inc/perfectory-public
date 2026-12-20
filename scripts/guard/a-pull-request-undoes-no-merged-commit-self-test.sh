#!/usr/bin/env bash
# Proves a-pull-request-undoes-no-merged-commit refuses the #1780 shape (a branch begun before a merged commit,
# squashed with `reset --soft` onto the newer main, so its one commit deletes what that commit added), and
# accepts the same branch rebased, the same branch never rebased, the merged lines moved to another file, a
# revert that names the commit by sha or by pull request, and a run with no base at all; and refuses the same
# squash with no pull request base (a branch push: origin/main is the base) and the be8c95f1f8 shape, an undo of a
# commit that deleted, which puts its lines back.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"
guard="$(cd "$(dirname "$0")" && pwd)/a-pull-request-undoes-no-merged-commit.sh"
fixture_root
repo="$FIXTURE_ROOT/repo"
trap 'rm -rf "$FIXTURE_ROOT"' EXIT
mkdir -p "$repo"
fixture_git "$repo" init -q
fixture_git "$repo" config user.email guard@example.invalid
fixture_git "$repo" config user.name guard
commit() {
  fixture_git "$repo" add -A
  fixture_git "$repo" -c commit.gpgsign=false commit -q -m "$1"
}
printf 'download once\n' >"$repo/download.txt"
commit "the start"
start="$(fixture_git "$repo" rev-parse HEAD)"
# The merged commit (#1777's place): a rig of 25 lines, merged after the branch began.
seq 1 25 | sed 's/^/rig step /' >"$repo/rig.txt"
commit "feat: the dev rig (#1777)"
merged="$(fixture_git "$repo" rev-parse HEAD)"
# The branch (#1780's place), begun at the start: it changes the download only.
fixture_git "$repo" checkout -q --detach "$start"
printf 'download with retries\n' >"$repo/download.txt"
commit "fix: retry the download"
branch="$(fixture_git "$repo" rev-parse HEAD)"

# Builds a head from the branch by "$2"; runs the guard on it against the main that has the merged commit.
expect() {
  local want=$1 label=$2 how=$3 message=${4:-}
  case "$how" in
    squashed) # the incident: the branch's tree as one commit on the newer main
      fixture_git "$repo" checkout -q --detach "$branch"
      fixture_git "$repo" reset -q --soft "$merged"
      fixture_git "$repo" -c commit.gpgsign=false commit -q -m "fix: retry the download${message:+

$message}" ;;
    rebased)
      fixture_git "$repo" checkout -q --detach "$merged"
      fixture_git "$repo" -c commit.gpgsign=false cherry-pick "$branch" >/dev/null ;;
    stale)
      fixture_git "$repo" checkout -q --detach "$branch" ;;
    moved) # the merged commit's lines kept, in another file (#1786 moved #1775's rig into one stack)
      fixture_git "$repo" checkout -q --detach "$merged"
      fixture_git "$repo" mv rig.txt stack.txt
      fixture_git "$repo" -c commit.gpgsign=false commit -q -m "refactor: one stack" ;;
  esac
  local base=$merged
  case "$label" in
    "no base at all") base="" ;;
    "a branch push: origin/main is the base") base=""; fixture_git "$repo" update-ref refs/remotes/origin/main "$merged" ;;
  esac
  if CHANGE_SCOPE_BASE="$base" CHANGE_SCOPE_HEAD=HEAD bash "$guard" "$repo" >"$FIXTURE_ROOT/out" 2>&1; then
    got=pass
  else
    got=fail
  fi
  fixture_git "$repo" update-ref -d refs/remotes/origin/main 2>/dev/null || true
  if [ "$got" != "$want" ]; then
    cat "$FIXTURE_ROOT/out" >&2
    echo "FAIL a-pull-request-undoes-no-merged-commit-self-test: $label: expected $want, got $got" >&2
    exit 1
  fi
}

expect fail "squashed onto the newer main (#1780)" squashed
expect pass "rebased onto the newer main" rebased
expect pass "never rebased" stale
expect pass "the merged lines moved to another file" moved
expect pass "a revert that names the commit" squashed "Reverts ${merged:0:12}"
expect pass "a revert that names the pull request" squashed "Reverts #1777"
expect pass "git's own revert message" squashed "This reverts commit $merged."
expect pass "no base at all" squashed
expect fail "a branch push: origin/main is the base" squashed

# be8c95f1f8's shape: the merged commit deleted (9a530ed60d, +522 -3222), and the squash puts the lines back.
fixture_git "$repo" checkout -q --detach "$start"
seq 1 12 | sed 's/^/old step /' >"$repo/old.txt"
commit "the old steps"
start=$(fixture_git "$repo" rev-parse HEAD)
seq 1 3 | sed 's/^/old step /' >"$repo/old.txt"
commit "chore: drop nine old steps"
merged=$(fixture_git "$repo" rev-parse HEAD)
fixture_git "$repo" checkout -q --detach "$start"
printf 'download with backoff\n' >"$repo/download.txt"
commit "fix: back off the download"
branch=$(fixture_git "$repo" rev-parse HEAD)
expect fail "an undo of a commit that deleted" squashed
expect pass "the same branch rebased" rebased
echo "OK a-pull-request-undoes-no-merged-commit-self-test"

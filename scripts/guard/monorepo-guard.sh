#!/usr/bin/env bash
# Runs every monorepo guard; with --branch, those the commits since main can break, which is what the branch's CI
# runs (minutes, not half an hour, on a laptop). Each guard documents the incident it prevents.
set -euo pipefail
dir="$(cd "$(dirname "$0")" && pwd)"
# Git starts a hook with GIT_DIR pointing at the real repository and
# GIT_WORK_TREE unset. A guard that builds a temporary git fixture inherits that
# binding, and every `git -C "$tmp" ...` it runs then addresses this checkout
# with $tmp as the working tree: on 2026-08-16 that put five `fixture` commits on
# the branch being pushed, one of which deleted 2,169 files -- including
# .github/workflows, so the pull request matched no workflow and reported no CI
# runs at all.
#
# This prologue used to normalize those variables and re-export them, which
# handed every guard a *usable* pointer at the real repository. Nothing under
# scripts/ reads them (guards address the repository by path), so the runner
# releases them instead. scripts/guard/lib/fixture-repo.sh holds the single
# definition of that release; hook-isolation-self-test.sh proves the children of
# this script inherit no binding, and that an unprotected fixture builder would
# still be corrupted by one.
. "$dir/lib/fixture-repo.sh"
# Lets a guard tell "run by the runner" from "run by hand" without handing it a
# repository binding to do it with.
export PERFECTORY_GUARD_RUNNER=monorepo-guard
# On Windows `python3` can be the Microsoft Store's alias: another Python than `python`, and refused ("Permission
# denied") while the machine is busy, which failed one guard or another at random. Every guard gets PATH's `python`.
python3_path="$(command -v python3 || true)"
case "$python3_path" in
  */WindowsApps/*)
    shims="$(mktemp -d)"
    trap 'rm -rf "$shims"' EXIT
    python_path="$(command -v python)"
    printf '#!/bin/sh\nexec "%s" "$@"\n' "$python_path" >"$shims/python3"
    chmod +x "$shims/python3"
    export PATH="$shims:$PATH"
    ;;
esac
root="$(cd "$dir/../.." && pwd -P)"
if [ "${1:-}" = --branch ]; then
  CHANGE_SCOPE_HEAD="$(git -C "$root" rev-parse HEAD)"
  CHANGE_SCOPE_BASE="$(git -C "$root" merge-base origin/main HEAD)"
  export CHANGE_SCOPE_EVENT=pull_request CHANGE_SCOPE_BASE CHANGE_SCOPE_HEAD
fi
repository_identity_gate="$root/scripts/guard/repository-identity-ci.sh"
legal_gate="$root/scripts/guard/legal-publication-ci.sh"
bash "$repository_identity_gate"
bash "$legal_gate"
# The ordered list of guards, and what each one reads, lives in
# tools/ci/change-scope.json. On a pull request the selector keeps
# the guards whose inputs changed; every other run is the whole list.
# Windows' Python ends its lines with \r\n, which would end each name with \r.
guards="$(python3 "$root/scripts/ci/guard_scope.py" select | tr -d '\r')" || exit 1
# A guard that compares compares against the base the selector used (change_scope.scope_env): a worker branch's
# push stands for the pull request it replaced, based where it left main. The workflow names only a pull request's
# base, so from 2026-12-16 (no pull requests) the comparing guards compared nothing on a branch push.
scope="$(cd "$root" && python3 -c '
import sys; sys.path.insert(0, "scripts/ci"); import change_scope
event, base, _ = change_scope.scope_env(); print(f"{event}\t{base}", end="")')" || exit 1
IFS=$'\t' read -r CHANGE_SCOPE_EVENT CHANGE_SCOPE_BASE <<<"$scope"
export CHANGE_SCOPE_EVENT CHANGE_SCOPE_BASE
# An `always` guard runs on every pull request and merge group, so it declares what it may cost:
# on 2026-10-28 the memory-cap guard took 8.5 minutes, six times per merge group. Judged on CI
# runners only; a laptop shell is several times slower and would refuse a push.
budgets="$(python3 "$root/scripts/ci/guard_scope.py" budgets | tr -d '\r')" || exit 1
rc=0
for g in $guards; do
  started=$SECONDS
  bash "$dir/$g.sh" || rc=1
  took=$((SECONDS - started))
  echo "guard-time: $g ${took}s" >&2
  budget="$(awk -v g="$g" '$1 == g { print $2 }' <<<"$budgets")"
  if [ -n "$budget" ] && [ "${GITHUB_ACTIONS:-}" = true ] && [ "$took" -gt "$budget" ]; then
    echo "FAIL guard-budget: $g took ${took}s, over its budget_seconds $budget in tools/ci/change-scope.json; give it \`paths\` or make it faster" >&2
    rc=1
  fi
done
exit "$rc"

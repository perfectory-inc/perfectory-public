#!/usr/bin/env bash
# The repository's OSV gate.
#
#   osv-scan.sh               a pull request, a merge group or a push to main (CHANGE_SCOPE_EVENT,
#                             CHANGE_SCOPE_BASE: the push's `before`) is judged by OSV-Scanner's own PR
#                             mode: the pinned upstream image scans the tracked lockfiles at the change's
#                             base and at its head, each under its own osv-scanner.toml, and its
#                             osv-reporter fails only on what the head adds. A push decides a deploy
#                             (scripts/deploy/release_checks.py), so an advisory published today on code
#                             main already had must not fail it (2026-12-01: seven did, every deploy
#                             after ec6cf85e was refused). The runs that report (schedule, manual) scan
#                             everything, `cargo xtask ci osv-gate`, whose `advisory` annotations page
#                             #alerts; they decide no deploy.
#   osv-scan.sh sarif <path>  the full scan of the checkout as SARIF, for code scanning; findings are
#                             not a failure, a scan that did not complete is.
#
# Upstream's reusable PR workflow checks out $GITHUB_BASE_REF, which GitHub sets only for pull
# requests: in a merge group it would compare the head with itself. This runs the same two binaries
# with the base commit the event names.
set -euo pipefail

OSV_IMAGE="ghcr.io/google/osv-scanner-action:v2.7.1@sha256:3fa25659351c9a5527b30d73b6f3c2ee0bcac106d6220948211d87379d08f243"
REPORT=target/supply-chain/osv-report.json
# Every lockfile kind the repository tracks; tools/xtask/src/ci.rs OSV_LOCKFILES is the same list (its test).
# OSV-Scanner reads any *.txt whose name holds `requirements` as pip's (uv pip compile's requirements-aws.txt and kin).
LOCKFILES=('*Cargo.lock' '*pnpm-lock.yaml' '*requirements*.txt')

work="${RUNNER_TEMP:?RUNNER_TEMP is unset; this runs in a GitHub Actions job}/osv"
rm -rf "$work"
mkdir -p "$work/out"

# scanner <tree> <format> <result>: the tracked lockfiles of <tree> under <tree>/osv-scanner.toml.
# Exit 0 is nothing outside the allow list, 1 findings; anything else is a scan that did not complete.
scanner() {
  local tree="$1" format="$2" result="$3" status=0 lockfile
  local lockfiles=() args=()
  git -C "$tree" ls-files -z -- "${LOCKFILES[@]}" >"$work/lockfiles"
  mapfile -d '' -t lockfiles <"$work/lockfiles"
  if [[ ${#lockfiles[@]} -eq 0 ]]; then
    echo "::error::no tracked lockfile in $tree"
    return 1
  fi
  for lockfile in "${lockfiles[@]}"; do
    args+=("--lockfile=/src/$lockfile")
  done
  bash scripts/ci/docker-pull.sh "$OSV_IMAGE"
  docker run --pull=never --rm -v "$tree:/src:ro" -v "$work/out:/out" --entrypoint /root/osv-scanner "$OSV_IMAGE" \
    scan --config=/src/osv-scanner.toml --format="$format" --output-file="/out/$result" \
    "${args[@]}" || status=$?
  if [[ $status -gt 1 || ! -s "$work/out/$result" ]]; then
    echo "::error::OSV-Scanner did not complete on $tree (exit $status), so there is no verdict"
    return 1
  fi
}

# reporter <old> <new>: osv-reporter's diff; fails when <new> holds an occurrence <old> does not.
reporter() {
  local old=()
  [[ -z "$1" ]] || old=("--old=/out/$1")
  docker run --pull=never --rm -v "$work/out:/out" --entrypoint /root/osv-reporter "$OSV_IMAGE" \
    "${old[@]}" --new="/out/$2" --output="/out/$2.sarif" --gh-annotations=true --fail-on-vuln=true
}

if [[ "${1:-}" == sarif ]]; then
  scanner "$PWD" sarif osv.sarif
  mkdir -p "${2%/*}"
  cp "$work/out/osv.sarif" "$2"
  exit 0
fi

# A push to a worker branch is judged as the pull request it stands for, against where it left main
# (change_scope.presubmit): a new branch's push names no `before` (all zeros), which no fetch can find.
scope="$(python3 -c '
import sys; sys.path.insert(0, "scripts/ci"); import change_scope
event, base, _ = change_scope.scope_env(); print(f"{event}\t{base}")')"
IFS=$'\t' read -r CHANGE_SCOPE_EVENT CHANGE_SCOPE_BASE <<<"$scope"

case "${CHANGE_SCOPE_EVENT:-}" in
  pull_request | push) ;;
  *) exec cargo xtask ci osv-gate --report-path "$REPORT" ;;
esac

# A gate that can no longer fail would pass every change: a planted advisory must be refused first
# (smallvec 1.6.0 is RUSTSEC-2021-0003).
mkdir -p "$work/planted"
git -C "$work/planted" init --quiet
printf '%s\n' 'version = 3' '' '[[package]]' 'name = "smallvec"' 'version = "1.6.0"' \
  'source = "registry+https://github.com/rust-lang/crates.io-index"' >"$work/planted/Cargo.lock"
: >"$work/planted/osv-scanner.toml"
git -C "$work/planted" add Cargo.lock osv-scanner.toml
scanner "$work/planted" json planted.json || true
if reporter "" planted.json >/dev/null 2>&1; then
  echo "::error::OSV-Scanner's PR mode passed a planted advisory (smallvec 1.6.0), so it cannot judge this change"
  exit 1
fi

base="${CHANGE_SCOPE_BASE:?the change names no base commit}"
git cat-file -e "$base^{commit}" 2>/dev/null || git fetch --quiet --no-tags --depth=1 origin "$base"
git worktree add --detach --quiet "$work/base" "$base"
trap 'git worktree remove --force "$work/base"' EXIT

scanner "$work/base" json old.json
scanner "$PWD" json new.json
# The run keeps the head's findings as an artifact.
mkdir -p "${REPORT%/*}"
cp "$work/out/new.json" "$REPORT"
reporter old.json new.json || {
  echo "::error::An npm package: run 'pnpm audit --fix' and then 'pnpm install' beside its pnpm-lock.yaml; pnpm writes the floor into pnpm-workspace.yaml."
  exit 1
}

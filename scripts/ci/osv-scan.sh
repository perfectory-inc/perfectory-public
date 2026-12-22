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
#   osv-scan.sh images <path> how many known vulnerabilities each image AWS runs holds (its operating system's
#                             packages too, which no lockfile names) and how many have a fix, as Markdown, and
#                             each critical or high one with a fix in the log; counted, never judged. A scan that
#                             did not complete fails.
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

# One row per vulnerability of an installed package, from the scanner's JSON as its own table counts them: neither an
# advisory the distribution calls unimportant nor a language package the distribution owns and patches
# (`experimental_pes`) is a row. An Ubuntu advisory names the release `Ubuntu:24.04:LTS`, the package `Ubuntu:24.04`.
# `fixed` is the version that ends it, if any does.
# shellcheck disable=SC2016 # jq's variables
IMAGE_FINDINGS='[.results[] | select(.experimental_pes | not) | .source.path as $path | .packages[] | .package as $p
  | (.vulnerabilities | INDEX(.id)) as $v | .groups[]
  | select([.experimental_analysis[]? | select(.unimportant or .called == false)] == [])
  | {path: $path, package: $p.name, version: $p.version, id: .ids[0], score: (.max_severity | tonumber? // 0),
     fixed: ([$v[.ids[]].affected[]?
       | select(.package.name == $p.name and (.package.ecosystem + ":" | startswith($p.ecosystem + ":")))
       | .ranges[]?.events[]?.fixed // empty] | first)}]
  | unique_by([.path, .package, .version, .id])'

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

if [[ "${1:-}" == images ]]; then
  mkdir -p "${2%/*}"
  python3 scripts/deploy/aws-release-images.py --newest >"$work/images"
  bash scripts/ci/docker-pull.sh "$OSV_IMAGE"
  printf '| image | platform | found | critical | high | fixable | fixable critical | fixable high |\n|---|---|---|---|---|---|---|---|\n' >"$2"
  while read -r name platform image; do
    DOCKER_DEFAULT_PLATFORM="$platform" bash scripts/ci/docker-pull.sh "$image"
    docker save --output "$work/out/image.tar" "$image"
    status=0
    docker run --pull=never --rm -v "$work/out:/out" --entrypoint /root/osv-scanner "$OSV_IMAGE" \
      scan image --archive /out/image.tar --format=json --output-file=/out/image.json </dev/null || status=$?
    # 0 none, 1 some, 128 no package it can read (a static binary alone).
    case "$status" in
      0 | 1)
        counts="$(jq -r "$IMAGE_FINDINGS"' | def severe(low; high): map(select(.score >= low and .score < high));
          map(select(.fixed)) as $fixable
          | [length, (severe(9; 11) | length), (severe(7; 9) | length), ($fixable | length),
             ($fixable | severe(9; 11) | length), ($fixable | severe(7; 9) | length)] | join(" | ")' "$work/out/image.json")"
        echo "::group::$name $platform: critical and high with a fix"
        jq -r "$IMAGE_FINDINGS"' | map(select(.fixed and .score >= 7)) | sort_by(-.score)[]
          | "\(.score) \(.package) \(.version) -> \(.fixed) \(.id)"' "$work/out/image.json"
        echo "::endgroup::"
        ;;
      128) counts="no package to read | | | | |" ;;
      *)
        echo "::error::OSV-Scanner did not complete on $name (exit $status)"
        exit 1
        ;;
    esac
    echo "| $name | $platform | $counts |" | tee -a "$2"
    # A runner's disk does not hold them all at once.
    docker image rm --force "$image" >/dev/null
    rm -f "$work/out/image.tar" "$work/out/image.json"
  done <"$work/images"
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
# The npm fix proposal (cargo xtask npm prepare-advisory-fix) reads the head's findings.
mkdir -p "${REPORT%/*}"
cp "$work/out/new.json" "$REPORT"
reporter old.json new.json

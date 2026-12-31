#!/usr/bin/env bash
# Runs the AWS code location's Dagster tests (of platforms/foundation-platform/orchestration/tests: test_dagster_*.py, and
# in any other file the tests that skip where Dagster is not installed, scripts/ci/dagster_only_tests.py)
# with the Dagster the location runs: an image of the same Python base, installed from the location's CI lock
# (orchestration/deploy/requirements-ci.txt: the hashed lock Dockerfile.aws installs, requirements-aws.txt, held as a
# constraint, and the dg CLI the image has no use for). Then the location as a dg project (orchestration/dg.toml):
# `dg check defs`, and what the change does to its definitions against its base (scripts/ci/dagster_defs_diff.py, a
# review aid printed and added to the job summary). The default CI runner has no Dagster,
# so those tests skip there ("requires dagster ..."); here the repository is mounted read-only and a test that still
# skips for want of Dagster fails the run. pytest-xdist spreads the tests over the runner's cores: one process took
# 776 s of the job's 15 minutes (2026-12-20), each test building the location's definitions afresh; over four cores
# 482 s, its slowest tests (35 to 75 s) left to the end, so an idle worker takes queued ones (worksteal).
#
# DEFS_SAME=1 makes it the proof of a move (the repository layout overhaul, coordinator 2026-12-18): any definition,
# code version or default status that differs from the base fails it, and so does a base that lists nothing. CI runs
# this job on main only (main_only), so a move runs it before it lands, where Docker runs.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
cd "$ROOT"

if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
  echo "foundation-dagster-aws: Docker Engine is required" >&2
  exit 1
fi

work="$(mktemp -d)"
log="$work/tests.log"
trap 'rm -rf "$work" 2>/dev/null || true' EXIT

# The location image's own base, read from Dockerfile.aws so the two cannot drift.
dagster_dir=platforms/foundation-platform/orchestration/deploy
base="$(sed -n 's/^FROM \(python:[^ ]*\)$/\1/p' "$dagster_dir/Dockerfile.aws" | tail -1)"
if [ -z "$base" ]; then
  echo "foundation-dagster-aws: no final python base in $dagster_dir/Dockerfile.aws" >&2
  exit 1
fi
SECONDS=0
cat >"$work/Dockerfile" <<DOCKERFILE
FROM $base
COPY requirements-ci.txt /tmp/requirements.txt
RUN pip install --no-cache-dir --require-hashes --only-binary=:all: -r /tmp/requirements.txt && rm /tmp/requirements.txt
DOCKERFILE
docker build --quiet --tag foundation-dagster-aws-tests:local --file "$work/Dockerfile" ./platforms/foundation-platform/orchestration/deploy
echo "foundation-dagster-aws: image ready in ${SECONDS}s"
(cd platforms/foundation-platform && python3 "$ROOT/scripts/ci/dagster_only_tests.py" orchestration/tests) >"$work/tests"
mapfile -t tests <"$work/tests"
status=0
# A PostgreSQL with no way out, and the tests in its network: their own loopback and nothing else.
postgres="$(python3 -c 'import json; print(json.load(open("platforms/foundation-platform/config/lakekeeper-canary.contract.json", encoding="utf-8"))["images"]["postgres"])')"
bash scripts/ci/docker-pull.sh "$postgres"
database="$(docker run --pull=never --detach --rm --network none -e POSTGRES_HOST_AUTH_METHOD=trust "$postgres")"
trap 'docker rm --force --volumes "$database" >/dev/null 2>&1 || true; rm -rf "$work" 2>/dev/null || true' EXIT
docker exec "$database" sh -c 'until pg_isready -q -h 127.0.0.1; do sleep 0.2; done'
docker run --pull=never --rm --network "container:$database" -v "$ROOT:/repo:ro" -w /repo/platforms/foundation-platform \
  -e DAGSTER_TEST_PG=127.0.0.1:5432 -e PYTHONDONTWRITEBYTECODE=1 -e PYTHONPATH=orchestration -e HOME=/tmp foundation-dagster-aws-tests:local \
  python -m pytest -n auto --dist worksteal -p no:cacheprovider -q -rs --durations=10 "${tests[@]}" \
  >"$log" 2>&1 || status=$?
grep -v -E ' - dagster - (INFO|DEBUG) - ' "$log" | grep -v -E '^\s*$' || true
if ((status)); then
  echo "foundation-dagster-aws: FAILED (exit $status)" >&2
  exit "$status"
fi
if grep -iE "^SKIPPED \[[0-9]+\] [^ ]+: (requires|.*dagster)" "$log"; then
  echo "foundation-dagster-aws: FAILED: the tests above skipped for want of the runtime this lane provides" >&2
  exit 1
fi

# The change's base: where it left main (on main, the commit before). Its tree generates its own declared artifacts.
head="$(git rev-parse HEAD)"
base="$(git merge-base HEAD origin/main 2>/dev/null || true)"
if [ -z "$base" ] || [ "$base" = "$head" ]; then
  base="$(git rev-parse HEAD~1)"
fi
mkdir -p "$work/base" "$work/out"
git archive "$base" platforms/foundation-platform scripts | tar -x -C "$work/base"
python3 "$work/base/scripts/catalog/declared_definitions.py" generate --root "$work/base" >/dev/null
# Each tree's dg project where its dg.toml is (a move of the location moves it).
project=platforms/foundation-platform/orchestration
base_project=.
for candidate in "$project/dagster" "$project"; do
  if [ -f "$work/base/$candidate/dg.toml" ]; then
    base_project="$candidate"
  fi
done
# DAGSTER_HOME: without it `dg check defs` makes its instance a temporary directory in the working one, which is the
# read-only repository here (main 2026-12-18: OSError read-only file system). PYTHONPATH=. : the project is not
# installed (the images name its folder the same way), and dg imports its components module in its own process.
dg_run() {
  docker run --pull=never --rm --network none -v "$ROOT:/repo:ro" -v "$work/base:/base:ro" -v "$work/out:/out" \
    -e PYTHONPATH=. -e PYTHONDONTWRITEBYTECODE=1 -e PYTHONUTF8=1 -e DAGSTER_DISABLE_TELEMETRY=1 -e HOME=/tmp -e DAGSTER_HOME=/tmp \
    foundation-dagster-aws-tests:local sh -c "$1"
}
# The code versions and default statuses dg does not list come from the head's script, run in each tree.
listed="python /repo/scripts/ci/dagster_defs_diff.py list ."
dg_run "cd /repo/$project && dg check defs --use-active-venv && dg list defs --json >/out/head.json && $listed >/out/head-list.json"
same=()
if [ "${DEFS_SAME:-}" = 1 ]; then
  same=(--same)
fi
if dg_run "cd /base/$base_project && dg list defs --json >/out/base.json && $listed >/out/base-list.json"; then
  python3 scripts/ci/dagster_defs_diff.py "${same[@]}" "$work/out/base.json" "$work/out/head.json" \
    "$work/out/base-list.json" "$work/out/head-list.json" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
elif [ "${DEFS_SAME:-}" = 1 ]; then
  echo "foundation-dagster-aws: the base ${base:0:10} lists no definitions; a move cannot be proven" >&2
  exit 1
else
  echo "foundation-dagster-aws: the base ${base:0:10} lists no definitions; no diff"
fi
echo "foundation-dagster-aws: OK"

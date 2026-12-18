#!/usr/bin/env bash
# The policy (tools/conftest/workflow, root ADR-0422) is judged by its Rego unit tests, run first; this file keeps
# only what Rego cannot see: the checker end to end, actionlint, the context JSON, and the terminal helper script.
set -euo pipefail
cd "$(dirname "$0")/../.."

checker="scripts/guard/check-workflow-policy.sh"
if [ ! -x "$checker" ]; then
  echo "FAIL workflow-policy-self-test: missing executable $checker" >&2
  exit 1
fi

test_root="$(mktemp -d)"
cleanup() {
  if [ -n "${test_root:-}" ] && [ -d "$test_root" ]; then
    rm -rf -- "$test_root"
  fi
}
trap cleanup EXIT

if ! bash scripts/ci/conftest.sh verify --policy tools/conftest/workflow --no-color; then
  echo "FAIL workflow-policy-self-test: a workflow policy unit test failed" >&2
  exit 1
fi

mkdir -p "$test_root/valid"
cat >"$test_root/actions.json" <<'JSON'
{
  "github_owned_allowed": true,
  "verified_allowed": false,
  "patterns_allowed": [
    "example/tool@1111111111111111111111111111111111111111"
  ]
}
JSON
cat >"$test_root/valid/example.yml" <<'YAML'
name: synthetic
on:
  pull_request:
    branches: [main]
  push:
    branches: [main]
permissions:
  contents: read
jobs:
  build:
    name: Build
    runs-on: ubuntu-24.04
    steps:
      - name: Checkout
        uses: actions/checkout@2222222222222222222222222222222222222222
        with:
          persist-credentials: false
      - name: Tool
        uses: example/tool@1111111111111111111111111111111111111111
  test:
    name: Test
    runs-on: windows-2022
    steps:
      - run: echo synthetic
  required:
    name: required/example
    if: ${{ always() }}
    needs: [build, test]
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@2222222222222222222222222222222222222222
        with:
          persist-credentials: false
      - name: Require every gate
        env:
          REQUIRED_RESULT_BUILD: ${{ needs.build.result }}
          REQUIRED_RESULT_TEST: ${{ needs.test.result }}
        working-directory: .
        run: bash scripts/ci/require-successful-needs.sh
YAML

"$checker" "$test_root/valid" "$test_root/actions.json" >/dev/null

# Everything the policy judges is a Rego unit test (tools/conftest/workflow/contracts_test.rego, run above).
# What stays here is what Rego cannot see: actionlint's refusal before the policy, the context JSON
# assembled by the checker, and the shared terminal helper script.
expect_rejected() {
  local label="$1"
  shift
  if "$checker" "$@" >/dev/null 2>&1; then
    echo "FAIL workflow-policy-self-test: accepted $label" >&2
    exit 1
  fi
}

# Root ADR-0422: the policy reads parsed YAML, so quoting, key spacing, tags and anchors cannot hide a key
# from it. One workflow written in those spellings parses to the valid document and must be accepted.
mkdir "$test_root/spelled"
sed 's/^  build:$/  "build":/; s/^permissions:$/permissions :/; s/^  contents: read$/  contents: !!str read/; s#^        uses: example/tool#        uses : example/tool#; s/^    name: Build$/    name: \&build_name Build/; s/^    name: Test$/    name: *build_name/' \
  "$test_root/valid/example.yml" >"$test_root/spelled/example.yml"
"$checker" "$test_root/spelled" "$test_root/actions.json" >/dev/null

# A duplicated key is a YAML error actionlint refuses before the policy reads anything.
mkdir "$test_root/actionlint-duplicate"
sed '0,/    runs-on: ubuntu-24.04/{s/    runs-on: ubuntu-24.04/    runs-on: ubuntu-24.04\n    runs-on: self-hosted/}' \
  "$test_root/valid/example.yml" >"$test_root/actionlint-duplicate/example.yml"
expect_rejected actionlint-duplicate-key "$test_root/actionlint-duplicate" "$test_root/actions.json"

# The checker's context: the audited Action list it assembles must reach the policy.
sed 's#example/tool@1111111111111111111111111111111111111111#example/other@1111111111111111111111111111111111111111#' \
  "$test_root/actions.json" >"$test_root/actions-drift.json"
expect_rejected action-outside-the-audited-list "$test_root/valid" "$test_root/actions-drift.json"

# The shared terminal helper itself is fail closed: at least one result is
# required and every mapped dependency must have succeeded.
REQUIRED_RESULT_BUILD=success REQUIRED_RESULT_TEST=success \
  scripts/ci/require-successful-needs.sh >/dev/null
if scripts/ci/require-successful-needs.sh >/dev/null 2>&1; then
  echo "FAIL workflow-policy-self-test: terminal helper accepted no dependencies" >&2
  exit 1
fi
if REQUIRED_RESULT_BUILD=success REQUIRED_RESULT_TEST=failure \
  scripts/ci/require-successful-needs.sh >/dev/null 2>&1; then
  echo "FAIL workflow-policy-self-test: terminal helper accepted a failed dependency" >&2
  exit 1
fi
if REQUIRED_RESULT_BUILD=success REQUIRED_RESULT_TEST=skipped \
  scripts/ci/require-successful-needs.sh >/dev/null 2>&1; then
  echo "FAIL workflow-policy-self-test: terminal helper accepted a skipped dependency" >&2
  exit 1
fi

# A scoped workflow (root ADR-0202) may skip its gated jobs only when its scope
# job succeeded and answered an explicit `false`.
scoped_ok() {
  env "$@" scripts/ci/require-successful-needs.sh >/dev/null 2>&1
}
scoped_ok CHANGE_SCOPE_RUN=false REQUIRED_RESULT_SCOPE=success REQUIRED_RESULT_BUILD=skipped || {
  echo "FAIL workflow-policy-self-test: terminal helper refused an untouched scoped area" >&2
  exit 1
}
for refused in   "CHANGE_SCOPE_RUN=true REQUIRED_RESULT_SCOPE=success REQUIRED_RESULT_BUILD=skipped"   "CHANGE_SCOPE_RUN=false REQUIRED_RESULT_SCOPE=failure REQUIRED_RESULT_BUILD=skipped"   "CHANGE_SCOPE_RUN=false REQUIRED_RESULT_SCOPE=skipped REQUIRED_RESULT_BUILD=skipped"   "CHANGE_SCOPE_RUN= REQUIRED_RESULT_SCOPE=success REQUIRED_RESULT_BUILD=skipped"   "CHANGE_SCOPE_RUN=false REQUIRED_RESULT_SCOPE=success REQUIRED_RESULT_BUILD=failure"   "CHANGE_SCOPE_RUN=false REQUIRED_RESULT_BUILD=skipped"; do
  # shellcheck disable=SC2086 # each case is a list of NAME=value words
  if scoped_ok $refused; then
    echo "FAIL workflow-policy-self-test: terminal helper accepted: $refused" >&2
    exit 1
  fi
done

# Root ADR-0324: in a touched area, exactly the jobs the scope job listed may be skipped.
scoped_ok CHANGE_SCOPE_RUN=true REQUIRED_RESULT_SCOPE=success 'CHANGE_SCOPE_SKIPPED=["kafka-integration", "build"]' \
  REQUIRED_RESULT_BUILD=skipped REQUIRED_RESULT_KAFKA_INTEGRATION=skipped REQUIRED_RESULT_TEST=success || {
  echo "FAIL workflow-policy-self-test: terminal helper refused jobs the scope job skipped" >&2
  exit 1
}
scoped_ok CHANGE_SCOPE_RUN=false REQUIRED_RESULT_SCOPE=success 'CHANGE_SCOPE_SKIPPED=[]' REQUIRED_RESULT_BUILD=skipped || {
  echo "FAIL workflow-policy-self-test: terminal helper refused an untouched area with an empty skip list" >&2
  exit 1
}
# shellcheck disable=SC2089,SC2090  # each case is a list of NAME=value words, its quotes literal
for refused in \
  'CHANGE_SCOPE_SKIPPED=["build"] REQUIRED_RESULT_TEST=skipped' \
  'CHANGE_SCOPE_SKIPPED=["build"] REQUIRED_RESULT_BUILD=failure' \
  'CHANGE_SCOPE_SKIPPED=["scope"] REQUIRED_RESULT_BUILD=success' \
  'CHANGE_SCOPE_SKIPPED=build REQUIRED_RESULT_BUILD=skipped' \
  'CHANGE_SCOPE_SKIPPED= REQUIRED_RESULT_BUILD=skipped' \
  'CHANGE_SCOPE_SKIPPED=["Build;x"] REQUIRED_RESULT_BUILD=skipped'; do
  # shellcheck disable=SC2086 # each case is a list of NAME=value words
  if scoped_ok CHANGE_SCOPE_RUN=true REQUIRED_RESULT_SCOPE=success $refused; then
    echo "FAIL workflow-policy-self-test: terminal helper accepted: $refused" >&2
    exit 1
  fi
done
if scoped_ok REQUIRED_RESULT_SCOPE=success 'CHANGE_SCOPE_SKIPPED=["build"]' REQUIRED_RESULT_BUILD=skipped; then
  echo "FAIL workflow-policy-self-test: terminal helper took a skip list without a scope answer" >&2
  exit 1
fi

echo "OK workflow-policy-self-test"

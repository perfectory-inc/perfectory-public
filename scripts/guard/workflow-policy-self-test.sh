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
YAML

"$checker" "$test_root/valid" "$test_root/actions.json" >/dev/null

# Everything the policy judges is a Rego unit test (tools/conftest/workflow/contracts_test.rego, run above).
# What stays here is what Rego cannot see: actionlint's refusal before the policy, the context JSON
# assembled by the checker.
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

echo "OK workflow-policy-self-test"

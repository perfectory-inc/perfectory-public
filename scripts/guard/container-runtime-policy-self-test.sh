#!/usr/bin/env bash
# What the Compose and Dockerfile policies refuse is their Rego unit tests (tools/conftest/compose/*_test.rego), run
# first. The fixtures below are what Rego cannot see: which files the guard reads, and that the engine's normalized model
# and the `# syntax=` frontend reach the policy.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"
cd "$(dirname "$0")/../.."
checker=scripts/guard/container-runtime-policy.sh
bash scripts/ci/conftest.sh verify --policy tools/conftest/compose --no-color

fixture_root
trap 'rm -rf -- "$FIXTURE_ROOT"' EXIT
pinned="example/tool:1.2.3@sha256:$(printf '1%.0s' {1..64})"

# expect <accepted|rejected> <label> <file> <content>: a repository holding that one file.
expect() {
  local root="$FIXTURE_ROOT/$2" verdict=accepted
  mkdir -p "$root"
  fixture_git "$root" init -q
  printf '%s\n' "$4" >"$root/$3"
  fixture_git "$root" add -A
  bash "$checker" "$root" >/dev/null 2>&1 || verdict=rejected
  [ "$verdict" = "$1" ] || { echo "FAIL container-runtime-policy-self-test: $verdict $2" >&2; exit 1; }
}

expect accepted pinned-compose compose.yml "services: {application: {image: '$pinned', ports: ['127.0.0.1:1:1']}}"
expect accepted pinned-dockerfile Dockerfile "FROM $pinned AS builder"
expect accepted dockerignore-is-no-dockerfile Dockerfile.dockerignore '**/tests'
expect rejected mutable-image-in-any-yaml stack.yml 'services: {application: {image: example/application:latest}}'
expect rejected mutable-image-behind-an-anchor compose.yml 'x-service: &defaults {image: example/application:latest}
services: {application: {<<: *defaults}}'
expect rejected include-of-another-file compose.yml 'include: [{path: hidden.yml}]
services: {application: {image: synthetic-application:local}}'
expect rejected mutable-dockerfile Dockerfile 'FROM example/runtime:latest'
expect rejected mutable-syntax-frontend Dockerfile "# syntax=example/dockerfile:latest
FROM $pinned"
echo "OK container-runtime-policy-self-test"

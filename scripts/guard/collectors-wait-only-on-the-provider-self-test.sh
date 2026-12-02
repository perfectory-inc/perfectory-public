#!/usr/bin/env bash
# Proves collectors-wait-only-on-the-provider.sh refuses what it claims to (root ADR-0629): the fixed
# 500 ms spacing that made the Onbid daily run take over three hours (a sleep in collector code, the
# spacing type, a spacing key in a source contract), a listed file that holds none any more (the list
# only shrinks) and a listed file without its reason; and that it passes a clean tree, a sleep in a
# test file, a sleep in a comment and the shared limiter outside the collector paths.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"

guard="$(cd "$(dirname "$0")" && pwd)/collectors-wait-only-on-the-provider.sh"
fixture_root
test_root="$FIXTURE_ROOT"
trap 'rm -rf -- "$test_root"' EXIT

fail() {
  echo "FAIL collectors-wait-only-on-the-provider-self-test: $*" >&2
  exit 1
}

# Fails with the guard's own output for the fixture labelled $1.
fail_showing() {
  local label="$1"
  shift
  echo "FAIL collectors-wait-only-on-the-provider-self-test: $*" >&2
  cat -- "$test_root/$label.out" >&2
  exit 1
}

publisher="platforms/foundation-platform/services/foundation-outbox-publisher/src"
contracts="platforms/foundation-platform/infra/lakehouse/contracts"

# A clean fixture tree in $1 with the baseline given as $2 (a JSON "files" array). The shared limiter
# sleeps outside the collector paths (shared/), which the guard does not read.
build() {
  local repo="$1" files="${2:-[]}"
  mkdir -p "$repo/tools/ci" "$repo/$publisher/onbid_collect" "$repo/$contracts" "$repo/shared"
  fixture_git "$repo" init -q --initial-branch=main
  printf '{ "files": %s }\n' "$files" >"$repo/tools/ci/fixed-provider-spacing.baseline.json"
  printf 'async fn ask(rate: &ProviderRate) { rate.acquire().await; }\n' >"$repo/$publisher/onbid_collect.rs"
  printf '{"base_url": "https://example.invalid", "request_timeout_seconds": 60}\n' \
    >"$repo/$contracts/source.contract.json"
  printf 'async fn hold() { tokio::time::sleep_until(until).await; }\n' >"$repo/shared/provider_rate.rs"
  printf '// tokio::time::sleep(spacing) is what this module no longer does\n' >"$repo/$publisher/onbid_collect/notes.rs"
  printf 'async fn fixture() { tokio::time::sleep(Duration::from_millis(1)).await; }\n' \
    >"$repo/$publisher/onbid_collect/tests.rs"
}

check() {
  local repo="$1" label="$2"
  fixture_git "$repo" add -A
  bash "$guard" "$repo" >"$test_root/$label.out" 2>&1
}

expect_refused() {
  local repo="$1" needle="$2" label="$3"
  if check "$repo" "$label"; then
    fail "$label: accepted"
  fi
  grep -qF "$needle" "$test_root/$label.out" || fail_showing "$label" "$label: refused for the wrong reason"
}

clean="$test_root/clean"
build "$clean"
check "$clean" clean || fail_showing clean "clean fixture refused"

# The incident's shape: a fixed sleep before every provider request.
sleep_between="$test_root/sleep"
build "$sleep_between"
printf 'async fn ask() { tokio::time::sleep(Duration::from_millis(500)).await; }\n' >"$sleep_between/$publisher/onbid_collect.rs"
expect_refused "$sleep_between" "$publisher/onbid_collect.rs: a sleep" sleep

spacing_type="$test_root/spacing-type"
build "$spacing_type"
printf 'struct Fetcher { spacing: ProviderRequestSpacing }\n' >"$spacing_type/$publisher/rtms_collect.rs"
expect_refused "$spacing_type" "$publisher/rtms_collect.rs: a fixed request spacing" spacing-type

contract="$test_root/contract"
build "$contract"
printf '{"base_url": "https://example.invalid", "request_spacing_ms": 500}\n' \
  >"$contract/$contracts/source.contract.json"
expect_refused "$contract" "source.contract.json: the key request_spacing_ms" contract

stale="$test_root/stale"
build "$stale" "[{\"path\": \"$publisher/onbid_collect.rs\", \"reason\": \"r\", \"removed_by\": \"x\"}]"
expect_refused "$stale" "holds no fixed wait any more" stale

reasonless="$test_root/reasonless"
build "$reasonless" "[{\"path\": \"$publisher/onbid_collect.rs\", \"reason\": \"\", \"removed_by\": \"\"}]"
printf 'async fn ask() { tokio::time::sleep(spacing).await; }\n' >"$reasonless/$publisher/onbid_collect.rs"
expect_refused "$reasonless" "names no reason or removed_by" reasonless

listed="$test_root/listed"
build "$listed" "[{\"path\": \"$publisher/onbid_collect.rs\", \"reason\": \"r\", \"removed_by\": \"x\"}]"
printf 'async fn ask() { tokio::time::sleep(spacing).await; }\n' >"$listed/$publisher/onbid_collect.rs"
check "$listed" listed || fail_showing listed "a listed file was refused"

echo "OK collectors-wait-only-on-the-provider-self-test"

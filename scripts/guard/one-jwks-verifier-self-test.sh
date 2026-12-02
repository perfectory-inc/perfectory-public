#!/usr/bin/env bash
# Proves one-jwks-verifier.sh refuses what it claims to (W123): a second JWKS fetcher (the
# 2026-12-02 shape: an area's own cache reading jwks_uri), a hand-written Jwk struct, a verifier
# whose refresh interval differs from the contract, and a missing verifier; and that it passes a
# clean tree and the same markers inside test code.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"

guard="$(cd "$(dirname "$0")" && pwd)/one-jwks-verifier.sh"
fixture_root
test_root="$FIXTURE_ROOT"
trap 'rm -rf -- "$test_root"' EXIT

# fail MESSAGE [OUTPUT_FILE]: the guard's own output follows the message.
fail() {
  echo "FAIL one-jwks-verifier-self-test: $1" >&2
  if [ -n "${2:-}" ]; then cat -- "$2" >&2; fi
  exit 1
}

build() {
  local repo="$1" interval="${2:-30}"
  mkdir -p "$repo/tools" "$repo/area/src" "$repo/web/lib"
  fixture_git "$repo" init -q --initial-branch=main
  cat >"$repo/tools/token-verification.contract.json" <<JSON
{"unknown_kid_refresh_min_interval_seconds": 30, "jwks_cache_max_age_seconds": 300,
 "verifiers": [{"path": "area/src/keys.rs", "language": "rust"},
               {"path": "web/lib/oidc.ts", "language": "typescript"}],
 "library_clients": []}
JSON
  cat >"$repo/area/src/keys.rs" <<RS
const JWKS_CACHE_MAX_AGE: Duration = Duration::from_secs(300);
const UNKNOWN_KID_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs($interval);
struct OpenIdConfiguration { jwks_uri: String }
RS
  printf 'createRemoteJWKSet(url, { cooldownDuration: 30_000, cacheMaxAge: 300_000 });\n' >"$repo/web/lib/oidc.ts"
  printf 'fn other() {}\n' >"$repo/area/src/other.rs"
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
  grep -qF "$needle" "$test_root/$label.out" || fail "$label: refused for the wrong reason" "$test_root/$label.out"
}

clean="$test_root/clean"
build "$clean"
check "$clean" clean || fail "clean fixture refused" "$test_root/clean.out"

second="$test_root/second"
build "$second"
printf 'struct Discovery { jwks_uri: String }\n' >"$second/area/src/other.rs"
expect_refused "$second" "area/src/other.rs:1: fetches or models a JWKS itself" second

hand="$test_root/hand"
build "$hand"
printf 'pub struct Jwk { n: String }\n' >"$hand/area/src/other.rs"
expect_refused "$hand" "area/src/other.rs:1: fetches or models a JWKS itself" hand

interval="$test_root/interval"
build "$interval" 0
expect_refused "$interval" "UNKNOWN_KID_REFRESH_MIN_INTERVAL must be 30" interval

missing="$test_root/missing"
build "$missing"
rm "$missing/web/lib/oidc.ts"
expect_refused "$missing" "web/lib/oidc.ts: listed as a verifier but missing" missing

tests="$test_root/tests"
build "$tests"
printf 'fn real() {}\n#[cfg(test)]\nmod tests {\n    const J: &str = "jwks_uri";\n}\n' >"$tests/area/src/other.rs"
mkdir -p "$tests/area/tests"
printf 'struct Jwks {}\n' >"$tests/area/tests/contract.rs"
check "$tests" tests || fail "test code was refused" "$test_root/tests.out"

echo "OK one-jwks-verifier-self-test"

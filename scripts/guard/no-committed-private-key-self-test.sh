#!/usr/bin/env bash
# Proves no-committed-private-key.sh refuses a PKCS#8 RSA key body whose PEM header code assembles
# at run time (the 2026-12-02 shape) and a PKCS#1 body, and passes a public key and a clean tree.
# The key starts are assembled here from parts, so this file holds none.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"

guard="$(cd "$(dirname "$0")" && pwd)/no-committed-private-key.sh"
fixture_root
test_root="$FIXTURE_ROOT"
trap 'rm -rf -- "$test_root"' EXIT

# fail MESSAGE [OUTPUT_FILE]: the guard's own output follows the message.
fail() {
  echo "FAIL no-committed-private-key-self-test: $1" >&2
  if [ -n "${2:-}" ]; then cat -- "$2" >&2; fi
  exit 1
}

build() {
  mkdir -p "$1/src"
  fixture_git "$1" init -q --initial-branch=main
  printf 'fn clean() {}\n' >"$1/src/lib.rs"
}

check() {
  fixture_git "$1" add -A
  bash "$guard" "$1" >"$test_root/$2.out" 2>&1
}

pkcs8="MII""Evg""IBADANBgkqhkiG9w0BAQEFAASC""BKgwggSk"
pkcs1="MII""Epa""IBAAKC""AQEAyRE6"
spki="MII""BIj""ANBgkqhkiG9w0BAQEFAAOC""AQ8AMIIB"

clean="$test_root/clean"
build "$clean"
printf 'const PUBLIC: &str = "%s";\n' "$spki" >"$clean/src/public.rs"
check "$clean" clean || fail "clean fixture refused" "$test_root/clean.out"

for kind in pkcs8 pkcs1; do
  case "$kind" in
    pkcs8) body="$pkcs8" ;;
    pkcs1) body="$pkcs1" ;;
  esac
  repo="$test_root/$kind"
  build "$repo"
  printf 'const BODY: &str = r"%s";
' "$body" >"$repo/src/lib.rs"
  if check "$repo" "$kind"; then
    fail "$kind body accepted"
  fi
  grep -qF "src/lib.rs:1: a private key body" "$test_root/$kind.out" || fail "$kind refused for the wrong reason" "$test_root/$kind.out"
done

echo "OK no-committed-private-key-self-test"

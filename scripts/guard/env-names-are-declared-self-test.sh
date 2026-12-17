#!/usr/bin/env bash
# Proves env-names-are-declared.sh refuses what it claims to (SSOT item 16): a declared name written
# as a string in Rust, an undeclared name two Rust files spell, a declared name nothing reads; and
# that it passes a clean tree.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"

guard="$(cd "$(dirname "$0")" && pwd)/env-names-are-declared.sh"
fixture_root
test_root="$FIXTURE_ROOT"
trap 'rm -rf -- "$test_root"' EXIT

fail() {
  echo "FAIL env-names-are-declared-self-test: $1" >&2
  if [ -n "${2:-}" ]; then cat -- "$2" >&2; fi
  exit 1
}

build() {
  local repo="$1" area="$1/platforms/foundation-platform"
  mkdir -p "$area/config" "$area/a/src" "$area/b/src"
  fixture_git "$repo" init -q --initial-branch=main
  printf '{"declared_names": {"names": ["FOUNDATION_PLATFORM_X"], "prefixes": []}}\n' \
    >"$area/config/environment-variable-naming.contract.json"
  printf 'const A: &str = foundation_shared_kernel::settings::names::X;\n' >"$area/a/src/lib.rs"
  printf 'const B: &str = "FOUNDATION_PLATFORM_ONLY_B";\n' >"$area/b/src/lib.rs"
}

check() {
  local repo="$1" want="$2" message="$3" out="$test_root/out"
  fixture_git "$repo" add -A
  if bash "$guard" "$repo" >"$out" 2>&1; then got=0; else got=1; fi
  [ "$got" = "$want" ] || fail "$message" "$out"
}

clean="$test_root/clean"; build "$clean"
check "$clean" 0 "a clean tree is refused"

copy="$test_root/copy"; build "$copy"
printf 'const C: &str = "FOUNDATION_PLATFORM_X";\n' >>"$copy/platforms/foundation-platform/b/src/lib.rs"
check "$copy" 1 "a declared name spelled as a string passes"

shared="$test_root/shared"; build "$shared"
printf 'const D: &str = "FOUNDATION_PLATFORM_ONLY_B";\n' >>"$shared/platforms/foundation-platform/a/src/lib.rs"
check "$shared" 1 "an undeclared name two Rust files spell passes"

stale="$test_root/stale"; build "$stale"
printf 'fn nothing() {}\n' >"$stale/platforms/foundation-platform/a/src/lib.rs"
check "$stale" 1 "a declared name nothing reads passes"

echo "OK env-names-are-declared-self-test"

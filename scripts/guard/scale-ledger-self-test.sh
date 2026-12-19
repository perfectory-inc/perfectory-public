#!/usr/bin/env bash
# Proves scale-ledger.sh passes a ledger whose pointers and paths agree, and refuses a pointer to a missing
# row, a row named twice and a location path that is not in the repository.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"

guard="$(cd "$(dirname "$0")" && pwd)/scale-ledger.sh"
fixture_root
test_root="$FIXTURE_ROOT"
trap 'rm -rf -- "$test_root"' EXIT

fail() {
  echo "FAIL scale-ledger-self-test: $*" >&2
  exit 1
}

build() {
  local repo="$1"
  mkdir -p "$repo/docs" "$repo/src"
  fixture_git "$repo" init -q --initial-branch=main
  {
    echo '| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |'
    echo '|---|---|---|---|---|---|'
    echo '| S01 | one task | two tasks | launch | 8 | `src/app.rs` |'
    echo '| S02 | no replica | replica | load | 37 | 없음 |'
  } >"$repo/docs/scale-ledger.md"
  echo '// one task for now (scale-ledger S01)' >"$repo/src/app.rs"
  fixture_git "$repo" add -A
}

expect_rejected() {
  local repo="$1" reason="$2"
  fixture_git "$repo" add -A
  if bash "$guard" "$repo" >/dev/null 2>&1; then
    fail "accepted $reason"
  fi
}

clean="$test_root/clean"
build "$clean"
bash "$guard" "$clean" >/dev/null || fail "refused a ledger whose pointers and paths agree"

missing_row="$test_root/missing-row"
build "$missing_row"
echo '// see scale-ledger S09' >"$missing_row/src/other.rs"
expect_rejected "$missing_row" "a pointer to a row the ledger does not have"

twice="$test_root/twice"
build "$twice"
echo '| S01 | again | again | again | 0 | 없음 |' >>"$twice/docs/scale-ledger.md"
expect_rejected "$twice" "a row named twice"

gone="$test_root/gone"
build "$gone"
echo '| S03 | gone | gone | gone | 0 | `src/gone.rs` |' >>"$gone/docs/scale-ledger.md"
expect_rejected "$gone" "a location path that is not in the repository"

echo "OK scale-ledger-self-test"

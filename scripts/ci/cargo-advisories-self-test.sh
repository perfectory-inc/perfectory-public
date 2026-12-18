#!/usr/bin/env bash
# Proves scripts/ci/cargo-advisories.sh can fail (root ADR-0271): a planted lockfile with a published
# advisory is refused and named, and a clean one passes. (Until 2026-12-04 it still tested the issue step
# #1579 removed, so it failed every night and the check gave no verdict from 2026-12-01 or earlier; W123o.) The fixture workspaces are written here, not tracked: a tracked Cargo.lock with
# a vulnerable crate would fail the repository OSV ratchet and this script's own default scan.
# Needs network (crates.io index, advisory database) and cargo-deny on PATH.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
script="$root/scripts/ci/cargo-advisories.sh"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

fail() {
  echo "FAIL cargo-advisories-self-test: $*" >&2
  exit 1
}

workspace() {
  local dir="$work/$1"
  mkdir -p "$dir/src"
  : >"$dir/src/lib.rs"
  printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2021"\npublish = false\n\n[workspace]\n' "$1" >"$dir/Cargo.toml"
}

# smallvec 0.6.13 carries RUSTSEC-2021-0003 (fixed in 0.6.14).
workspace planted
cat >>"$work/planted/Cargo.toml" <<'TOML'

[dependencies]
smallvec = "=0.6.13"
TOML
cat >"$work/planted/Cargo.lock" <<'LOCK'
version = 4

[[package]]
name = "maybe-uninit"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "60302e4db3a61da70c0cb7991976248362f30319e88850c487b9b95bbf059e00"

[[package]]
name = "planted"
version = "0.0.0"
dependencies = [
 "smallvec",
]

[[package]]
name = "smallvec"
version = "0.6.13"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f7b0758c52e15a8b5e3691eae6cc559f08eee9406e548a4477ba4e67770a82b6"
dependencies = [
 "maybe-uninit",
]
LOCK
workspace clean
printf 'version = 4\n\n[[package]]\nname = "clean"\nversion = "0.0.0"\n' >"$work/clean/Cargo.lock"

if bash "$script" check "$work/planted.md" "$work/planted" >"$work/planted.log" 2>&1; then
  fail "passed a lockfile with RUSTSEC-2021-0003"
fi
grep -q 'RUSTSEC-2021-0003' "$work/planted.md" || fail "the summary does not name RUSTSEC-2021-0003"
grep -q "planted" "$work/planted.md" || fail "the summary does not name the workspace"
# In a GitHub run the advisory is also an annotation, which scripts/ci/security_alerts.py reads (root ADR-0278).
GITHUB_ACTIONS=true bash "$script" check "$work/annotated.md" "$work/planted" >"$work/annotated.log" 2>/dev/null || true
grep -Fxq "::error title=advisory::RUSTSEC-2021-0003 cargo:$work/planted" "$work/annotated.log" \
  || fail "the advisory is not an annotation in a GitHub run"
GITHUB_ACTIONS='' bash "$script" check "$work/plain.md" "$work/planted" >"$work/plain.log" 2>/dev/null || true
if grep -q '^::' "$work/plain.log"; then fail "an annotation was printed outside GitHub Actions"; fi
if ! bash "$script" check "$work/clean.md" "$work/clean" >"$work/clean.log" 2>&1; then
  cat "$work/clean.log" >&2
  fail "refused a workspace with no dependency"
fi
[ ! -s "$work/clean.md" ] || fail "a clean workspace wrote a finding"
# One refusing workspace refuses the run even when another passes.
if bash "$script" check "$work/both.md" "$work/clean" "$work/planted" >/dev/null 2>&1; then
  fail "a clean workspace hid a refused one"
fi

# Checking every workspace, an ignore of the root deny.toml is stale only when no workspace encounters it.
printf 'RUSTSEC-0000-0001\nRUSTSEC-0000-0002\nRUSTSEC-0000-0001\n' >"$work/not-detected"
stale_ids="$(bash "$script" stale 2 "$work/not-detected")"
[ "$stale_ids" = RUSTSEC-0000-0001 ] \
  || fail "an ignore one workspace encounters is called stale, or one none does is not"

echo "OK cargo-advisories-self-test"

#!/usr/bin/env bash
# Proves the guard refuses what it claims to (root ADR-0291 §4, ADR-0379): the real source contract
# passes, and on a copy of it a served_edition moved by hand, without its promotion, fails the guard.
set -euo pipefail
cd "$(dirname "$0")/../.."

repository_root="$(pwd -P)"
guard="$repository_root/scripts/guard/parcel-edition-promotion-is-readiness-gated.sh"
real="platforms/foundation-platform/datasets/silver/parcel-boundary/vworld-parcel-source-objects.json"
test_root="$(mktemp -d)"
if command -v cygpath >/dev/null 2>&1; then test_root="$(cygpath -m "$test_root")"; fi
cleanup() {
  case "${test_root:-}" in
    /tmp/*|/var/tmp/*|[A-Za-z]:/*) rm -rf -- "$test_root" ;;
    *) echo "FAIL parcel-edition-promotion-is-readiness-gated-self-test: unsafe temp path" >&2 ;;
  esac
}
trap cleanup EXIT
fail() { echo "FAIL parcel-edition-promotion-is-readiness-gated-self-test: $*" >&2; exit 1; }
py() { if command -v python3 >/dev/null 2>&1; then PYTHONIOENCODING=utf-8 python3 "$@"; else PYTHONIOENCODING=utf-8 python "$@"; fi; }

bash "$guard" >/dev/null || fail "the real contract does not pass"

# A served edition moved by hand, without its promotion, fails the guard.
# The candidate is the first held edition that is not served, picked by what it is, never by name.
mkdir -p "$test_root/hand"
cp "$real" "$test_root/hand/contract.json"
py - "$test_root/hand" <<'PY'
import json, sys
from pathlib import Path
path = Path(sys.argv[1]) / "contract.json"
contract = json.loads(path.read_text(encoding="utf-8"))
contract["served_edition"] = next(name for name in sorted(contract["editions"]) if name != contract["served_edition"])
path.write_text(json.dumps(contract, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
PY
if bash "$guard" "$repository_root" "$test_root/hand/contract.json" >/dev/null 2>&1; then fail "accepted a served edition moved by hand"; fi

echo "OK parcel-edition-promotion-is-readiness-gated-self-test"

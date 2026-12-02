#!/usr/bin/env bash
# One JWKS verifier per area, holding tools/token-verification.contract.json (W123). The rule and
# the incident it prevents live in the Python checker; this wrapper only finds Python.
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
checker="$(cd "$(dirname "$0")" && pwd)/one-jwks-verifier.py"

if command -v python3 >/dev/null 2>&1 && python3 -c '' >/dev/null 2>&1; then
  exec python3 "$checker" "$root"
fi
exec python "$checker" "$root"

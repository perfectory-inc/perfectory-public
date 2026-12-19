#!/usr/bin/env bash
# The scale ledger, docs/scale-ledger.md, and the pointers to it agree. The rule lives in the Python checker; this
# wrapper only finds Python.
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
checker="$(cd "$(dirname "$0")" && pwd)/scale-ledger.py"

if command -v python3 >/dev/null 2>&1; then
  exec python3 "$checker" "$root"
fi
exec python "$checker" "$root"

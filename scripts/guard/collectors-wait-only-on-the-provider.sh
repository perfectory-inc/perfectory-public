#!/usr/bin/env bash
# No collector waits a fixed time between provider requests (root ADR-0629). The rule, the incident it
# prevents and the shrink-only baseline live in the Python checker; this wrapper only finds Python.
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
checker="$(cd "$(dirname "$0")" && pwd)/collectors-wait-only-on-the-provider.py"

if command -v python3 >/dev/null 2>&1; then
  exec python3 "$checker" "$root"
fi
exec python "$checker" "$root"

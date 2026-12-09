#!/usr/bin/env bash
# An acceptance gate's numbers live in its one list and nowhere else (root ADR-0647). The rule and the incident
# it prevents live in the Python checker; this wrapper only finds Python.
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
checker="$(cd "$(dirname "$0")" && pwd)/acceptance-gates-come-from-the-list.py"

if command -v python3 >/dev/null 2>&1; then
  exec python3 "$checker" "$root"
fi
exec python "$checker" "$root"

#!/usr/bin/env bash
# Every output the pipeline makes has a producer that runs (an enabled host job or an unpaused AWS
# lane), and the known gaps only shrink. The rule, the incident it prevents and the ratchet live in
# the Python checker; this wrapper only finds Python.
set -euo pipefail

root="${1:-$(cd "$(dirname "$0")/../.." && pwd)}"
checker="$(cd "$(dirname "$0")" && pwd)/every-output-has-a-running-producer.py"

if command -v python3 >/dev/null 2>&1; then
  exec python3 "$checker" "$root"
fi
exec python "$checker" "$root"

#!/usr/bin/env bash
# Prevents: an image that compiles a crate without a file the crate compiles in. 2026-10-29: the publisher image lacked
# contracts/, and no release was built for 11 hours (images-hold-what-they-compile.py).
set -euo pipefail
cd "$(dirname "$0")/../.."
exec python3 scripts/guard/images-hold-what-they-compile.py .

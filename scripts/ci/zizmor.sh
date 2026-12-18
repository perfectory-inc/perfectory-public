#!/usr/bin/env bash
# Runs the pinned zizmor release (aqua.yaml) with the given arguments, from the repository root. aqua
# downloads, checks and caches it (root ADR-0197, its aqua addendum).
set -euo pipefail
cd "$(dirname "$0")/../.."
exec python3 scripts/ci/aqua.py exec -- zizmor "$@"

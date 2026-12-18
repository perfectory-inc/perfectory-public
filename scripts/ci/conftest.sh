#!/usr/bin/env bash
# Runs the pinned Conftest release (aqua.yaml) with the given arguments, from the repository root.
# Conftest evaluates the Rego policies under tools/conftest/ against structured inputs; `conftest verify`
# runs their `_test.rego` unit tests. aqua downloads, checks and caches it (root ADR-0197, its aqua addendum).
set -euo pipefail
cd "$(dirname "$0")/../.."
exec python3 scripts/ci/aqua.py exec -- conftest "$@"

#!/usr/bin/env bash
# Runs the pinned Opengrep release (aqua.yaml) with the given arguments, from the repository root.
# Opengrep is the LGPL Semgrep engine fork: the rule files under tools/semgrep/rules are ordinary Semgrep
# rules, and `--test` runs their annotated fixtures. Semgrep CE itself is only on PyPI (a wheel and its
# dependency tree), so it cannot be pinned the same way. aqua downloads, checks and caches it (root
# ADR-0197, its aqua addendum).
set -euo pipefail
cd "$(dirname "$0")/../.."
exec python3 scripts/ci/aqua.py exec -- opengrep "$@"

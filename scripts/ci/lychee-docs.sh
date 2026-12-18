#!/usr/bin/env bash
# Monorepo-wide internal-link check (docs recurrence gate, Phase D) via lychee.
#
# Runs lychee's own release binary, pinned in aqua.yaml and installed by aqua (root ADR-0197, its aqua
# addendum), against the root lychee.toml SSOT
# (offline: internal links only). CI, the pre-push hook and a local run execute the same path, with
# no wrapper Action and no container: the container run once printed its whole summary and then
# never returned, holding the pre-push hook for 3492 seconds, and the hook's budget has no Docker
# (W126f item 9). The check itself takes about sixteen seconds.
set -euo pipefail
cd "$(dirname "$0")/../.."

python3 scripts/ci/aqua.py exec -- lychee --config lychee.toml --offline --no-progress './**/*.md'

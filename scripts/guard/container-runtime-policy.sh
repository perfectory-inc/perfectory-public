#!/usr/bin/env bash
# Every Compose file and Dockerfile the tree tracks, judged by the Conftest policies in tools/conftest/compose. A Compose
# file is first normalized by the pinned `docker compose config`: the engine resolves anchors, `extends`, `include` and
# `!reset`, so no rule needs a YAML subset. A Dockerfile is read by Conftest's Dockerfile parser (BuildKit's).
# How a script or workflow fetches an image is the semgrep rule images-are-fetched-by-the-helper.
set -euo pipefail
root="${1:-.}"
guard_root="$(cd "$(dirname "$0")/../.." && { pwd -W 2>/dev/null || pwd -P; })"
exec python3 "$guard_root/scripts/guard/container-runtime-policy.py" "$root"

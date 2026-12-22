#!/usr/bin/env bash
# `reuse lint` over the committed files, by the digest-pinned official image. The image runs as its own user, so it
# reads an export of HEAD: a worktree's .git names a path the container does not have.
set -euo pipefail
cd "$(dirname "$0")/../.."
source tools/container-images.env
bash scripts/ci/docker-pull.sh "$REUSE_IMAGE"
tree="$(mktemp -d)"
trap 'rm -rf -- "$tree"' EXIT
git archive HEAD | tar -x -C "$tree"
chmod 755 "$tree"
docker run --pull=never --rm --network none --read-only --cap-drop ALL -v "$tree":/data:ro -w /data "$REUSE_IMAGE" lint

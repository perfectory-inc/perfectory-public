#!/usr/bin/env bash
# The one place a CI job fetches a container image (guard: container-runtime-policy).
#
#   docker-pull.sh IMAGE...            each IMAGE is name[:tag]@sha256:<64 hex>, or one the release made
#                                      (scripts/deploy/images.py): its tag is the hash of what it is made of, and
#                                      our registry never moves a tag. One already in the engine is skipped,
#                                      the rest are pulled
#   docker-pull.sh --compose ARGS... [-- SERVICE...]
#                                      the digest-pinned images of `docker compose ARGS config
#                                      --images [SERVICE...]` (no SERVICE: every service of the
#                                      active profiles), pulled the same way. A `name:local` image
#                                      is the caller's own build and is left alone.
#
# Each pull is retried with backoff (5 s, 15 s, 30 s: four tries in under a minute). The callers
# then start containers with `docker run --pull=never`, so the run itself never reaches a registry.
#
# Prevents: 2026-12-02 the merge-queue run 46927421499 (boundary vertical slice) died on
#   Get "https://ghcr.io/v2/maplibre/martin/manifests/sha256:…": EOF
# `docker run` pulls a missing image itself and asks for the manifest once. dockerd's
# --max-download-attempts retries layer downloads only, not that request
# (https://docs.docker.com/reference/cli/dockerd/), so one dropped connection failed the job and
# cost the queue a cycle; a second GHCR transient did the same by 12-03.
# Flags: https://docs.docker.com/reference/cli/docker/container/run/#pull,
# https://docs.docker.com/reference/cli/docker/compose/config/.
set -euo pipefail

delays=(5 15 30)
ours='^[0-9]{12}\.dkr-ecr\.[a-z0-9-]+\.on\.aws/[a-z0-9/-]+:[0-9a-f]{20}$'

with_retry() {
  local attempt=0
  until "$@"; do
    if ((attempt == ${#delays[@]})); then
      echo "FAIL docker-pull: '$*' failed $((attempt + 1)) times" >&2
      return 1
    fi
    echo "docker-pull: '$*' failed; trying again in ${delays[attempt]}s" >&2
    sleep "${delays[attempt]}"
    attempt=$((attempt + 1))
  done
}

if [ "$#" -eq 0 ]; then
  echo "usage: docker-pull.sh IMAGE... | docker-pull.sh --compose COMPOSE-ARGS..." >&2
  exit 2
fi

if [ "$1" = "--compose" ]; then
  shift
  compose_args=()
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do
    compose_args+=("$1")
    shift
  done
  [ "${1:-}" != "--" ] || shift
  listing="$(docker compose "${compose_args[@]}" config --images "$@")"
  set --
  while IFS= read -r image; do
    image="${image%$'\r'}"
    [[ "$image" =~ @sha256:[0-9a-f]{64}$ ]] && set -- "$@" "$image"
  done <<<"$listing"
  [ "$#" -gt 0 ] || exit 0
fi

for image in "$@"; do
  if ! [[ "$image" =~ @sha256:[0-9a-f]{64}$ || "$image" =~ $ours ]]; then
    echo "FAIL docker-pull: '$image' is not pinned (name:tag@sha256:<64 hex>, or our registry's name:<content hash>)" >&2
    exit 2
  fi
  docker image inspect "$image" >/dev/null 2>&1 && continue
  with_retry docker pull --quiet "$image" >/dev/null
done

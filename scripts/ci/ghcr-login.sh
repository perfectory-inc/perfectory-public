#!/usr/bin/env bash
# Signs the job in to ghcr.io with its token: `ghcr-login.sh TOOL...`, each TOOL docker or skopeo.
#
# Each sign-in is retried with backoff (5 s, 15 s, 30 s: four tries in under a minute), as
# scripts/ci/docker-pull.sh retries a pull.
#
# Prevents: 2026-12-10 13:41Z the release build 48557119025 (Build the AWS images) died on
#   Error response from daemon: Get "https://ghcr.io/v2/": denied: denied
# GHCR refused the job's token for a moment: the next release builds signed in with the same token
# kind. One refusal failed the release, and every deploy waited for the next merge.
set -euo pipefail

: "${GITHUB_TOKEN:?the job token}" "${GITHUB_ACTOR:?}"
delays=(5 15 30)

[ "$#" -gt 0 ] || { echo "usage: ghcr-login.sh docker|skopeo..." >&2; exit 2; }
for tool in "$@"; do
  case "$tool" in
    docker | skopeo) ;;
    *) echo "usage: ghcr-login.sh docker|skopeo... (not $tool)" >&2; exit 2 ;;
  esac
done

sign_in() {
  if [ "$1" = docker ]; then
    printf '%s' "$GITHUB_TOKEN" | docker login ghcr.io --username "$GITHUB_ACTOR" --password-stdin
  else
    printf '%s' "$GITHUB_TOKEN" | skopeo login --username "$GITHUB_ACTOR" --password-stdin ghcr.io
  fi
}

for tool in "$@"; do
  attempt=0
  until sign_in "$tool"; do
    if ((attempt == ${#delays[@]})); then
      echo "FAIL ghcr-login: ghcr.io refused $tool $((attempt + 1)) times" >&2
      exit 1
    fi
    echo "ghcr-login: ghcr.io refused $tool; trying again in ${delays[attempt]}s" >&2
    sleep "${delays[attempt]}"
    attempt=$((attempt + 1))
  done
done

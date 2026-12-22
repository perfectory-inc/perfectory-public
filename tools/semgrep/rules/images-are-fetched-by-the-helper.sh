#!/usr/bin/env bash
# Fixture for tools/semgrep/rules/images-are-fetched-by-the-helper.yml (`opengrep scan --test`). Not run.
# ruleid: images-are-fetched-by-the-helper
docker pull "$IMAGE"
# ruleid: images-are-fetched-by-the-helper
docker image pull "$IMAGE"
# ruleid: images-are-fetched-by-the-helper
token="$(docker run --rm "$IMAGE" true)"
# ruleid: images-are-fetched-by-the-helper
docker container run --rm "$IMAGE" true
# ok: images-are-fetched-by-the-helper
docker run --pull=never --rm "$IMAGE" true
# ok: images-are-fetched-by-the-helper
bash scripts/ci/docker-pull.sh "$IMAGE"

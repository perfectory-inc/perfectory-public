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
# ruleid: images-are-fetched-by-the-helper
[ $# -gt 0 ] && docker pull "$1"
# ruleid: images-are-fetched-by-the-helper
name=${ref#*/}; docker run --rm "$name"
# ruleid: images-are-fetched-by-the-helper
docker \
  run --rm "$IMAGE" true
# ok: images-are-fetched-by-the-helper
docker run \
  --pull=never --rm "$IMAGE" true

# ruleid: images-are-built-from-this-repository
docker build -t local https://example.com/repository.git
# ruleid: images-are-built-from-this-repository
docker build -t local - < Dockerfile
# ruleid: images-are-built-from-this-repository
docker buildx build -t local "$CONTEXT"
# ruleid: images-are-built-from-this-repository
docker buildx build --build-context base=https://example.com/a.tar.gz .
# ruleid: images-are-built-from-this-repository
docker build \
  --tag local \
  git@example.com:a/b.git
# ruleid: images-are-built-from-this-repository
docker build -t local https://example.com/repository.git; ls .
# ruleid: images-are-built-from-this-repository
docker --debug build -t local "$CONTEXT"
# ruleid: images-are-built-from-this-repository
docker build -t local ./../outside
# ok: images-are-built-from-this-repository
docker build -t local . && true
# ok: images-are-built-from-this-repository
docker build --quiet --tag local --file "$work/Dockerfile" ./platforms/example
# ok: images-are-built-from-this-repository
docker build \
  --tag local \
  .
# ruleid: dockerfile-frontend-is-pinned
# syntax=example/dockerfile:latest
# ok: dockerfile-frontend-is-pinned
# syntax=example/dockerfile:1@sha256:0000000000000000000000000000000000000000000000000000000000000000

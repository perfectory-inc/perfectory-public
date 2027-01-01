# The identity configuration's runner (infra/aws identity-config.tf): OpenTofu with this module and its lock file in
# the image, so the task's definition carries no source (a definition is at most 64 KiB: aws-apply 50726499453,
# 2026-12-21) and the module a task applies is its release's. Built for linux/arm64
# (docker-bake.json, identity-config). The OpenTofu image refuses to be a base
# since 1.10, so its binary is copied onto a shell image (https://opentofu.org/docs/intro/install/docker/), the same
# pin scripts/ci/install-tofu.sh copies from.
FROM alpine:3.25@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
COPY --from=ghcr.io/opentofu/opentofu:1.13.14@sha256:ed9dfb73fcce0b08e68c94c1584287b7b8a089c8a29be2d6330c4f6e2bee4ce8 /usr/local/bin/tofu /usr/local/bin/tofu
# curl keeps an error's body (Connect's code and message), and jq reads the application API's answers field by field
# (main.tf, console_app_login_v2). No version: Alpine keeps only the newest one, so a pin stops building.
RUN apk add --no-cache curl jq
WORKDIR /work
COPY main.tf .terraform.lock.hcl ./

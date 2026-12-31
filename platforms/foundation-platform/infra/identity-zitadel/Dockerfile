# The identity configuration's runner (infra/aws identity-config.tf): OpenTofu with this module and its lock file in
# the image, so the task's definition carries no source (a definition is at most 64 KiB: aws-apply 50726499453,
# 2026-12-21) and the module a task applies is its release's. Built for linux/arm64 and published by digest with the
# release's AWS images (scripts/deploy/aws-images-build.py, identity-config). The OpenTofu image refuses to be a base
# since 1.10, so its binary is copied onto a shell image (https://opentofu.org/docs/intro/install/docker/), the same
# pin scripts/ci/install-tofu.sh copies from.
FROM alpine:3.25@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
COPY --from=ghcr.io/opentofu/opentofu:1.13.13@sha256:d81dd6c4c57a513130c322e491ee88aa0524ff210e84a0b2f117f36f789bcf5a /usr/local/bin/tofu /usr/local/bin/tofu
# curl keeps an error's body (Connect's code and message), and jq reads the application API's answers field by field
# (main.tf, console_app_login_v2). No version: Alpine keeps only the newest one, so a pin stops building.
RUN apk add --no-cache curl jq
WORKDIR /work
COPY main.tf .terraform.lock.hcl member-secret.sh ./

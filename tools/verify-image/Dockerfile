# The image `scripts/verify/cargo-verify.sh` verifies inside, and the one test image on the data host:
# the signed release carries it (compose.verify-image.yml, build-only) and the deploy
# tags it perfectory-verify:local there, so a crate test on the host runs in exactly this environment.
# On 2026-11-21 the host had a second, hand-written definition (perfectory-rust-test:20261121b, its
# own apt list and its own copy of the sccache pin); every value below comes from a file CI reads.
#
# It exists so verification can run with no network. Every area's apt dependencies are baked here
# instead of installed per run, which removes the only step that needed the internet: `xtask`'s
# `ensure_apt` finds them present and returns without touching apt. Cargo is already offline against
# the mounted registry, and `--network none` then makes "offline verification" a property of the
# sandbox rather than a claim about what the tests happen to reach.
#
# The base is written out rather than taken as a build argument, because
# `scripts/guard/check-container-runtime-policy.sh` requires every `FROM` to name a digest it can
# read — a variable defeats that, and the rule is right: a reference nobody can audit is the thing it
# exists to stop. Every other Dockerfile here does the same.
#
# That makes this the second copy of a value `tools/container-images.env` also holds, so
# scripts/catalog/sync-technology-versions.py writes it from there. This image layers onto the harness's
# toolchain; a drift between them would verify against something other than what CI runs.
FROM node:24.22.3-bookworm@sha256:49f7adaf9f1574bc45c20ea317139b39a59d7e758d0e93745e112fd85cb42623 AS node-tools

ENV COREPACK_HOME=/opt/corepack \
    PNPM_HOME=/opt/pnpm \
    PATH=/opt/pnpm:$PATH
RUN mkdir -p "$COREPACK_HOME" "$PNPM_HOME" /pnpm/store \
  && corepack enable --install-directory "$PNPM_HOME" \
  && corepack prepare pnpm@12.21.0 --activate
WORKDIR /warm/edge-workers
# The edge Workers' pnpm workspace: its lockfile, the overrides and allowBuilds (esbuild, workerd) the install
# needs, which pnpm 11+ reads only from pnpm-workspace.yaml, and every member's manifest.
COPY platforms/foundation-platform/services/package.json platforms/foundation-platform/services/pnpm-lock.yaml platforms/foundation-platform/services/pnpm-workspace.yaml ./
COPY platforms/foundation-platform/services/edge-worker/package.json ./edge-worker/package.json
COPY platforms/foundation-platform/services/foundation-by-pnu-gateway/package.json ./foundation-by-pnu-gateway/package.json
COPY platforms/foundation-platform/services/foundation-map-edit-gateway/package.json ./foundation-map-edit-gateway/package.json
COPY platforms/foundation-platform/services/foundation-profile-gateway/package.json ./foundation-profile-gateway/package.json
COPY platforms/foundation-platform/services/foundation-tile-gateway/package.json ./foundation-tile-gateway/package.json
# `pnpm fetch` omitted platform-specific optional packages (pnpm 9) even when the
# lockfile contains them.  workerd and esbuild resolve their Linux binaries
# through optionalDependencies, so perform the exact Linux install while the
# image still has network access and retain its content-addressed store only.
RUN pnpm install --frozen-lockfile --store-dir /pnpm/store \
  && rm -rf node_modules ./*/node_modules

FROM rust:1.99.1-bookworm@sha256:665b6e0a9290a7298236c08c6e4f1e754e3f0d9b70421c434daa3dfba888d63e

# The union of `Area::apt_deps` in tools/xtask/src/main.rs, the list CI installs through
# scripts/ci/apt-install.sh. scripts/catalog/sync-technology-versions.py fails when the two sets differ: the
# host's hand-built test image of 2026-11-21 carried its own list (clang added, python3-pytest
# missing) and so tested in an environment CI never ran.
#
# The slow, rarely changing layers come first and the Node store last: the store changes with the
# profile gateway's lockfile, and before it sat above apt, so a lockfile bump rebuilt every layer.
#
# cmake drives the aws-lc-sys build (the vendored librdkafka and its libssl/libsasl2/libcurl/zlib
# transports left with the Kafka broadcaster). python3 and python3-pytest run the
# Foundation python suites. libclang-dev: bindgen generates the BoringSSL bindings of the court auction browser
# sessions (wreq).
RUN apt-get update \
  && apt-get install -y --no-install-recommends \
    cmake \
    libclang-dev \
    python3 \
    python3-pytest \
  && rm -rf /var/lib/apt/lists/*

# The toolchain, resolved from the repository's own pin rather than from a list repeated here.
# `rust-toolchain.toml` asks for components the base image does not ship (`rust-analyzer`,
# `rust-src`), and rustup installs the missing ones the first time it runs inside the tree — over the
# network, which a `--network none` run cannot do. Installing at build time is what makes the run
# offline.
#
# `rustup toolchain install` with no arguments reads the file and installs exactly what it names, so
# the pin keeps one home. Copying the list into this Dockerfile would make two, and they would drift.
# The context is the repository root, narrowed by the root .dockerignore to the files this image
# copies.
COPY rust-toolchain.toml /toolchain/rust-toolchain.toml
WORKDIR /toolchain
RUN rustup toolchain install
WORKDIR /

# Warm aqua's root with actionlint. `scripts/guard/check-workflow-policy.sh` runs
# `scripts/ci/actionlint.sh`, which installs a checksum-pinned release on first use — the last thing
# in the guard chain that reached the network, and the reason a network-less run died there without
# printing a verdict.
#
# The install runs through that script, scripts/ci/aqua.py and the one pinned fetcher (which brings aqua
# itself) rather than a copy of their logic, so the version keeps its single home in `aqua.yaml` and the
# SHA-256 in `aqua-checksums.json` (its aqua addendum). aqua's root and the fetcher's cache sit
# at fixed paths rather than under a home directory, so whichever user the container runs as finds them; the
# root is read-only to that user, so aqua does not record when a tool was last used. It needs a workflow to
# lint before it will exit zero, so it is pointed at a stub: the subject here is the cache, not this file.
#
# sccache comes through the fetcher alone: the version and SHA-256 CI's scripts/ci/sccache-setup.sh fetches
# live only in tools/sccache.env. The image carries the binary and a cache directory; it does not set
# RUSTC_WRAPPER, so cargo-verify.sh builds as before and a test run opts in with
# `-e RUSTC_WRAPPER=sccache -e CARGO_INCREMENTAL=0 -v "${scratch}/sccache:/sccache"`.
ENV PERFECTORY_PINNED_CACHE=/opt/perfectory-pinned \
    AQUA_ROOT_DIR=/opt/aquaproj-aqua \
    AQUA_DISABLE_TRACKING=true
COPY aqua.yaml aqua-checksums.json /warm/
COPY tools/aqua.env tools/sccache.env tools/pinned-artifacts.json /warm/tools/
COPY tools/aqua/ /warm/tools/aqua/
COPY scripts/ci/actionlint.sh scripts/ci/aqua.py scripts/ci/fetch_pinned.py /warm/scripts/ci/
COPY platforms/foundation-platform/orchestration/redaction/redact.py /warm/platforms/foundation-platform/orchestration/redaction/
RUN set -eu; \
  mkdir -p /warm/.github/workflows; \
  printf 'name: warm\non:\n  push:\njobs:\n  warm:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: "true"\n' \
    > /warm/.github/workflows/warm.yml; \
  cd /warm && PYTHONDONTWRITEBYTECODE=1 bash scripts/ci/actionlint.sh .github/workflows; \
  PYTHONDONTWRITEBYTECODE=1 python3 scripts/ci/fetch_pinned.py tool sccache --output /warm/sccache.tar.gz; \
  tar -xzf /warm/sccache.tar.gz -C /usr/local/bin --strip-components=1 --wildcards '*/sccache'; \
  chmod 0755 /usr/local/bin/sccache; \
  /usr/local/bin/sccache --version; \
  chmod -R a+rX "$PERFECTORY_PINNED_CACHE" "$AQUA_ROOT_DIR"; \
  rm -rf /warm
# The host runs mount one shared volume here; 20G is what fits beside the per-run target volumes on
# the data host's Docker disk (405 GB free, measured 2026-11-21).
ENV SCCACHE_DIR=/sccache \
    SCCACHE_CACHE_SIZE=20G

COPY --from=node-tools /usr/local/bin/node /usr/local/bin/node
COPY --from=node-tools /usr/local/lib/node_modules/corepack /usr/local/lib/node_modules/corepack
COPY --from=node-tools /opt/corepack /opt/corepack
COPY --from=node-tools /opt/pnpm /opt/pnpm
COPY --from=node-tools /pnpm/store /pnpm/store
ENV COREPACK_HOME=/opt/corepack \
    PNPM_HOME=/opt/pnpm \
    PATH=/opt/pnpm:$PATH

# Docker COPY dereferences `/usr/local/bin/corepack` from the Node image. Recreate
# the relative symlink after copying the module so its internal imports resolve.
RUN ln -s ../lib/node_modules/corepack/dist/corepack.js /usr/local/bin/corepack

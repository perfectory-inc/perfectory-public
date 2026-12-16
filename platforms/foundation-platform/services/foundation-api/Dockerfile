# CI's compiler cache (root ADR-0294 path B, W126d): the release build (scripts/deploy/foundation-release-build.py)
# puts the pinned sccache in this empty stage's place, and when its job holds the store's key it hands the settings in
# as the secret `sccache`, which the cargo RUN below sources. Without them (a build by hand, a fork's pull request),
# or with a key the store refuses (sccache v0.18.0 then fails to start its server: src/server.rs storage check),
# it compiles as before. Every unchanged crate then comes from the cache, the C/C++
# ones too (cc-rs takes RUSTC_WRAPPER=sccache as its C/C++ wrapper).
FROM scratch AS sccache

FROM rust:1.99.1-bookworm@sha256:665b6e0a9290a7298236c08c6e4f1e754e3f0d9b70421c434daa3dfba888d63e AS builder
WORKDIR /workspace
# Toolchain pin is the base image tag (the rust: tag, enforced by
# scripts/guard/technology-version-consistency.sh); the root rust-toolchain.toml is
# outside this build context, so cargo uses the image default (tools/technology-versions.contract.json rust_toolchain).
COPY Cargo.toml Cargo.lock /workspace/
COPY crates /workspace/crates
COPY services /workspace/services
COPY migrations /workspace/migrations
# lakehouse-domain derives each by-PNU data kind's Gold table from its line here (root ADR-0193 §9).
COPY config/r2-connections.contract.json /workspace/config/r2-connections.contract.json
# collection-domain and lakehouse-domain read the provider ids and table-name rules from here (root ADR-0626 §1).
COPY config/naming.contract.json /workspace/config/naming.contract.json
# The broker check's live VWorld register reads its credential names from here (root ADR-0550 §5).
COPY config/environment-variable-naming.contract.json /workspace/config/environment-variable-naming.contract.json
# lakehouse-domain derives the HUB family lanes' Silver tables from their family files (root ADR-0551).
COPY infra/lakehouse/contracts/hub-lane-family-*.v1.json /workspace/infra/lakehouse/contracts/
# What a PNU is: foundation-shared-kernel compiles it in (SSOT item 3).
COPY infra/lakehouse/contracts/pnu.contract.json /workspace/infra/lakehouse/contracts/pnu.contract.json
# lakehouse-infrastructure snapshot_pin.rs compiles in the reader tags (SSOT program item 11).
COPY infra/lakehouse/contracts/lakehouse-maintenance.contract.json /workspace/infra/lakehouse/contracts/lakehouse-maintenance.contract.json
RUN --mount=type=secret,id=sccache --mount=type=bind,from=sccache,target=/opt/sccache \
    if [ -s /run/secrets/sccache ]; then . /run/secrets/sccache; "$RUSTC_WRAPPER" --start-server || unset RUSTC_WRAPPER; fi \
    && cargo build --locked --release -p foundation-api --bin foundation-api --bin foundation-migrate \
    && if [ -n "${RUSTC_WRAPPER:-}" ]; then "${RUSTC_WRAPPER}" --stop-server; fi

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS runtime
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=builder /workspace/target/release/foundation-api /usr/local/bin/foundation-api
COPY --from=builder /workspace/target/release/foundation-migrate /usr/local/bin/foundation-migrate
# GET /catalog/v1/pipeline-graph reads the registry at run time. Its default path is resolved against
# the build tree, which the runtime image does not have, so the endpoint answered 500 in production
# until the registry was carried here and named by its environment variable (2026-09-30).
COPY docs/catalog/pipeline-graph.v1.json /usr/local/share/foundation-platform/pipeline-graph.v1.json
ENV FOUNDATION_PLATFORM_PIPELINE_GRAPH_REGISTRY_PATH=/usr/local/share/foundation-platform/pipeline-graph.v1.json
# GET /data-catalog/v1/scheduled-jobs lists the jobs of this job list (root ADR-0165), carried the
# same way and for the same reason.
COPY orchestration/jobs.v1.json /usr/local/share/foundation-platform/jobs.v1.json
ENV FOUNDATION_PLATFORM_SCHEDULED_JOBS_PATH=/usr/local/share/foundation-platform/jobs.v1.json
# And what each job reads, writes and waits on, as job_specs.py renders it (root ADR-0188).
COPY orchestration/job-dependencies.v1.json /usr/local/share/foundation-platform/job-dependencies.v1.json
ENV FOUNDATION_PLATFORM_JOB_DEPENDENCIES_PATH=/usr/local/share/foundation-platform/job-dependencies.v1.json
# /metrics names each source's expected cadence from the endpoint catalog (root ADR-0443).
COPY docs/catalog/public-source-endpoint-catalog.v1.json /usr/local/share/foundation-platform/public-source-endpoint-catalog.v1.json
ENV FOUNDATION_PLATFORM_SOURCE_ENDPOINT_CATALOG_PATH=/usr/local/share/foundation-platform/public-source-endpoint-catalog.v1.json
USER 10001:10001
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=5s --retries=5 \
    CMD ["/usr/local/bin/foundation-api", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/foundation-api"]

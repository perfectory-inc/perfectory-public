# CI's compiler cache: the release build (scripts/deploy/foundation-release-build.py)
# puts the pinned sccache in this empty stage's place, and when its job holds the store's key it hands the settings in
# as the secret `sccache`, which the cargo RUN below sources. Without them (a build by hand, a fork's pull request),
# or with a key the store refuses (sccache v0.18.0 then fails to start its server: src/server.rs storage check),
# it compiles as before. Every unchanged crate then comes from the cache, the C/C++
# ones too (cc-rs takes RUSTC_WRAPPER=sccache as its C/C++ wrapper).
FROM scratch AS sccache

FROM rust:1.99.1-bookworm@sha256:665b6e0a9290a7298236c08c6e4f1e754e3f0d9b70421c434daa3dfba888d63e AS builder
WORKDIR /workspace
# Toolchain pin is the base image tag (the rust: tag, written by
# scripts/catalog/sync-technology-versions.py); the root rust-toolchain.toml is
# outside this build context, so cargo uses the image default (tools/technology-versions.contract.json rust_toolchain).
COPY Cargo.toml Cargo.lock /workspace/
COPY crates /workspace/crates
COPY apps/foundation-api /workspace/apps/foundation-api
COPY apps/foundation-data-api /workspace/apps/foundation-data-api
COPY apps/foundation-listing-api /workspace/apps/foundation-listing-api
COPY apps/foundation-member-api /workspace/apps/foundation-member-api
COPY apps/foundation-outbox-publisher /workspace/apps/foundation-outbox-publisher
COPY migrations /workspace/migrations
# Everything the crates compile in (include_str!, sqlx::migrate!) lives in these folders, copied whole: a file named one by
# one here was forgotten when a crate began to read it, and every release build failed for 11 hours (2026-10-29).
COPY config /workspace/config
COPY contracts /workspace/contracts
COPY datasets /workspace/datasets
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
# GET /data-catalog/v1/lanes lists the AWS lanes of this job list, and a run-now names one of
# them, carried the same way and for the same reason.
COPY orchestration/jobs.v1.json /usr/local/share/foundation-platform/jobs.v1.json
ENV FOUNDATION_PLATFORM_SCHEDULED_JOBS_PATH=/usr/local/share/foundation-platform/jobs.v1.json
USER 10001:10001
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=5s --retries=5 \
    CMD ["/usr/local/bin/foundation-api", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/foundation-api"]

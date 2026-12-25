# The Gongzzang API as the platform account runs it. CI builds it into the signed release with the other AWS images
# (scripts/deploy/aws-images-build.py GONGZZANG_BUILDS); its build context is the repository root, because
# shared-kernel compiles in the platform's land-category contract. Files keep their repository paths under /repo.
FROM rust:1.99.1-bookworm@sha256:665b6e0a9290a7298236c08c6e4f1e754e3f0d9b70421c434daa3dfba888d63e AS builder
WORKDIR /repo
COPY config/land-categories.contract.json config/land-categories.contract.json
COPY apps/gongzzang/Cargo.toml apps/gongzzang/Cargo.lock apps/gongzzang/
COPY apps/gongzzang/crates apps/gongzzang/crates
COPY apps/gongzzang/services apps/gongzzang/services
# gongzzang-migrate embeds the migrations (sqlx::migrate!), which the platform's gongzzang migrate task runs.
COPY apps/gongzzang/migrations apps/gongzzang/migrations
RUN cargo build --locked --release --manifest-path apps/gongzzang/Cargo.toml -p gongzzang-api --bin gongzzang-api --bin gongzzang-migrate

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS runtime
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=builder /repo/apps/gongzzang/target/release/gongzzang-api /usr/local/bin/gongzzang-api
COPY --from=builder /repo/apps/gongzzang/target/release/gongzzang-migrate /usr/local/bin/gongzzang-migrate
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/gongzzang-api"]

# The Gongzzang API as the platform account runs it. CI builds it into the signed release with the other AWS images
# (scripts/deploy/aws-images-build.py); its build context is the repository root, because shared-kernel compiles in
# the platform's land-category contract.
FROM rust:1.99.1-bookworm@sha256:665b6e0a9290a7298236c08c6e4f1e754e3f0d9b70421c434daa3dfba888d63e AS builder
WORKDIR /repo/products/gongzzang
COPY platforms/foundation-platform/config/land-categories.contract.json /repo/platforms/foundation-platform/config/land-categories.contract.json
COPY products/gongzzang/Cargo.toml products/gongzzang/Cargo.lock /repo/products/gongzzang/
COPY products/gongzzang/crates /repo/products/gongzzang/crates
COPY products/gongzzang/services /repo/products/gongzzang/services
RUN cargo build --locked --release -p gongzzang-api --bin gongzzang-api

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS runtime
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=builder /repo/products/gongzzang/target/release/gongzzang-api /usr/local/bin/gongzzang-api
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/gongzzang-api"]

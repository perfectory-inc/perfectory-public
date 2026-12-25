# The Dawneer console as the data host runs it. CI builds it into the signed
# release with the other compose images; the host never builds it.
FROM node:24.24.0-bookworm@sha256:94e2ee3f505eff24c7ce2b866a6df9285f9652c42c9beefd1070ec3effc13e1f AS web
WORKDIR /repo
# pnpm's version is package.json `packageManager`; corepack reads it.
# pnpm 11 and later read their settings (overrides, allowBuilds) only from pnpm-workspace.yaml.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml /repo/
COPY packages /repo/packages
COPY consoles/dawneer/web/package.json /repo/consoles/dawneer/web/
RUN corepack enable && pnpm install --frozen-lockfile
COPY consoles/dawneer/web /repo/consoles/dawneer/web
RUN pnpm -C consoles/dawneer/web build

FROM rust:1.99.1-bookworm@sha256:665b6e0a9290a7298236c08c6e4f1e754e3f0d9b70421c434daa3dfba888d63e AS builder
WORKDIR /workspace
COPY consoles/dawneer/Cargo.toml consoles/dawneer/Cargo.lock /workspace/
COPY consoles/dawneer/server /workspace/server
RUN cargo build --locked --release -p dawneer-server

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=builder /workspace/target/release/dawneer-server /usr/local/bin/dawneer-server
COPY --from=web /repo/consoles/dawneer/web/dist /usr/local/share/dawneer/web
ENV DAWNEER_WEB_DIR=/usr/local/share/dawneer/web
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/dawneer-server"]

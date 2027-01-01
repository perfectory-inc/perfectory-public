# The staff console as the platform account runs it: Next's standalone server. The release builds it with
# the other AWS images (docker-bake.json), after scripts/ci/generate-declared.sh wrote the web's
# generated files (src/lib/listing-report.json, src/lib/sido-lanes.json). Its settings are read at run time
# (web/src/server/settings.ts), never at build. The context is the repository root, where the webs' one lock is.
FROM node:24.24.0-bookworm@sha256:94e2ee3f505eff24c7ce2b866a6df9285f9652c42c9beefd1070ec3effc13e1f AS builder
WORKDIR /repo
# pnpm's version is package.json `packageManager`; corepack reads it. Only the web and the packages it uses install.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml /repo/
COPY consoles/dawneer/web/package.json /repo/consoles/dawneer/web/
COPY packages/korean/package.json /repo/packages/korean/
COPY packages/platform/package.json /repo/packages/platform/
COPY packages/ui/package.json /repo/packages/ui/
COPY packages/web-session/package.json /repo/packages/web-session/
RUN corepack enable && pnpm install --frozen-lockfile --filter "@perfectory/dawneer-web..."
# What packages/platform is generated from, which the build does first.
COPY platforms/foundation-platform/generated/openapi /repo/platforms/foundation-platform/generated/openapi
COPY platforms/foundation-platform/contracts/schema-registry /repo/platforms/foundation-platform/contracts/schema-registry
COPY platforms/foundation-platform/config/r2-connections.contract.json /repo/platforms/foundation-platform/config/
COPY packages /repo/packages
COPY consoles/dawneer/web /repo/consoles/dawneer/web
RUN NEXT_TELEMETRY_DISABLED=1 pnpm -C consoles/dawneer/web build

FROM node:24.24.0-bookworm-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202 AS runtime
WORKDIR /app
# The tunnel in front (cloudflared) keeps a quiet connection for 90 seconds, the end-to-end run's front door for 120. Node
# closes one after 6 by itself, and a write sent as it closes is answered 502: whoever is in front closes first.
ENV NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 PORT=3120 HOSTNAME=0.0.0.0 KEEP_ALIVE_TIMEOUT=125000
COPY --from=builder /repo/consoles/dawneer/web/.next/standalone /app
COPY --from=builder /repo/consoles/dawneer/web/.next/static /app/consoles/dawneer/web/.next/static
# One executable, which the release's start check runs with no settings (scripts/deploy/image_checks.py).
RUN printf '#!/bin/sh\nexec node /app/consoles/dawneer/web/server.js "$@"\n' >/usr/local/bin/dawneer-console \
    && chmod 0755 /usr/local/bin/dawneer-console
USER 10001:10001
EXPOSE 3120
ENTRYPOINT ["/usr/local/bin/dawneer-console"]
